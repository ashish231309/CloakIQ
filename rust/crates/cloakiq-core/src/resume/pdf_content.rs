//! The content stream of one page: pdf.js's `getTextContent`, item for
//! item — the operator loop, the text state, and the whitespace model
//! that decides where spaces and line breaks fall.

use super::pdf_font::{Font, FontReader};
use super::pdf_read::{Dict, Lexer, Obj, Page, Pdf, Token};
use super::ResumeError;

/// One item of `getTextContent`: what `pageItemsToText` reads back.
pub(crate) struct TextItem {
    pub str: String,
    /// `None` skips the item, as an item without a transform does.
    pub transform: Option<[f64; 6]>,
    pub width: f64,
    pub height: f64,
    pub has_eol: bool,
}

/// Reads every text item of a page, in content-stream order.
pub(crate) fn page_text_items(pdf: &Pdf, page: &Page) -> Result<Vec<TextItem>, ResumeError> {
    let mut interpreter = Interpreter::new(pdf, page);
    interpreter.run(&page.contents)?;
    interpreter.flush();
    Ok(interpreter.items)
}

/// Runs a page's content streams with a painter attached: the render pass's
/// twin of [`page_text_items`], collecting nothing and painting images.
pub(crate) fn render_run(
    pdf: &Pdf,
    page: &Page,
    painter: &mut super::pdf_render::Painter,
) -> Result<(), ResumeError> {
    let mut interpreter = Interpreter::new(pdf, page);
    interpreter.painter = Some(painter);
    interpreter.run(&page.contents)?;
    interpreter.flush();
    Ok(())
}

/// A PDF matrix `[a b c d e f]`.
type Matrix = [f64; 6];

const IDENTITY: Matrix = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// `Util.transform(m1, m2)`: m1 × m2.
fn transform(m1: &Matrix, m2: &Matrix) -> Matrix {
    [
        m1[0] * m2[0] + m1[1] * m2[2],
        m1[0] * m2[1] + m1[1] * m2[3],
        m1[2] * m2[0] + m1[3] * m2[2],
        m1[2] * m2[1] + m1[3] * m2[3],
        m1[4] * m2[0] + m1[5] * m2[2] + m2[4],
        m1[4] * m2[1] + m1[5] * m2[3] + m2[5],
    ]
}

/// One argument of an operator, arrays included.
#[allow(dead_code)] // `Bool` and `Null` are consumed, never read.
enum Arg {
    Int(i64),
    Real(f64),
    Name(String),
    Str(Vec<u8>),
    Bool(bool),
    Null,
    Array(Vec<Arg>),
}

impl Arg {
    fn number(&self) -> f64 {
        match self {
            Arg::Int(value) => *value as f64,
            Arg::Real(value) => *value,
            _ => 0.0,
        }
    }

    fn name(&self) -> &str {
        match self {
            Arg::Name(name) => name,
            _ => "",
        }
    }
}

/// The text state of `pdf.js`'s `TextState`, ctm and all: one object the
/// graphics stack clones and restores.
#[derive(Clone)]
struct State {
    ctm: Matrix,
    /// The current fill colour, RGB — what an image mask paints with.
    fill: [f64; 3],
    text_matrix: Matrix,
    text_line_matrix: Matrix,
    font: Option<Font>,
    font_key: Option<(u32, u16)>,
    loaded_name: String,
    font_size: f64,
    text_h_scale: f64,
    text_rise: f64,
    char_spacing: f64,
    word_spacing: f64,
    leading: f64,
}

impl State {
    fn new() -> State {
        State {
            ctm: IDENTITY,
            fill: [0.0, 0.0, 0.0],
            text_matrix: IDENTITY,
            text_line_matrix: IDENTITY,
            font: None,
            font_key: None,
            loaded_name: String::new(),
            font_size: 0.0,
            text_h_scale: 1.0,
            text_rise: 0.0,
            char_spacing: 0.0,
            word_spacing: 0.0,
            leading: 0.0,
        }
    }

    fn translate_text_matrix(&mut self, x: f64, y: f64) {
        let m = &mut self.text_matrix;
        m[4] += m[0] * x + m[2] * y;
        m[5] += m[1] * x + m[3] * y;
    }

    fn translate_text_line_matrix(&mut self, x: f64, y: f64) {
        let m = &mut self.text_line_matrix;
        m[4] += m[0] * x + m[2] * y;
        m[5] += m[1] * x + m[3] * y;
    }

    fn carriage_return(&mut self) {
        let leading = self.leading;
        self.translate_text_line_matrix(0.0, -leading);
        self.text_matrix = self.text_line_matrix;
    }

    /// `getCurrentTextTransform`: ctm × textMatrix × the text-state matrix.
    fn current_text_transform(&self) -> Matrix {
        let font = self.font.as_ref();
        let mut tsm = [
            self.font_size * self.text_h_scale,
            0.0,
            0.0,
            self.font_size,
            0.0,
            self.text_rise,
        ];
        if let Some(font) = font {
            if font.is_type3()
                && (self.font_size <= 1.0 || font.char_bbox())
                && font.font_matrix() != [0.001, 0.0, 0.0, 0.001, 0.0, 0.0]
            {
                if let Some(bbox) = font.type3_bbox() {
                    let glyph_height = bbox[3] - bbox[1];
                    if glyph_height > 0.0 {
                        tsm[3] *= glyph_height * font.font_matrix()[3];
                    }
                }
            }
        }
        // pdf.js: `Util.transform(ctm, Util.transform(textMatrix, tsm))`
        // with its operand order — tsm first, then the text matrix, then the
        // CTM; `transform(a, b)` here maps a first and b over it, so the
        // nesting reads the other way round.
        let inner = transform(&tsm, &self.text_matrix);
        transform(&inner, &self.ctm)
    }
}

/// The metrics `textContentItem` keeps after its item has been pushed.
#[derive(Clone, Copy)]
struct StaleMeta {
    width: f64,
    height: f64,
    not_a_space: f64,
    tracking_space_min: f64,
    negative_space_max: f64,
}

/// The half-built text item of pdf.js's `textContentItem`.
struct Live {
    transform: Matrix,
    str: Vec<String>,
    width: f64,
    total_width: f64,
    height: f64,
    total_height: f64,
    has_eol: bool,
    text_advance_scale: f64,
    not_a_space: f64,
    tracking_space_min: f64,
    negative_space_max: f64,
    space_in_flow_min: f64,
    space_in_flow_max: f64,
}

const TRACKING_SPACE_FACTOR: f64 = 0.102;
const NOT_A_SPACE_FACTOR: f64 = 0.03;
const NEGATIVE_SPACE_FACTOR: f64 = -0.2;
const SPACE_IN_FLOW_MIN_FACTOR: f64 = 0.102;
const SPACE_IN_FLOW_MAX_FACTOR: f64 = 0.6;
const VERTICAL_SHIFT_RATIO: f64 = 0.25;

struct Interpreter<'a> {
    pdf: &'a Pdf,
    view: [f64; 4],
    resources: Vec<Dict>,
    state: State,
    stack: Vec<State>,
    fonts: FontReader<'a>,
    items: Vec<TextItem>,
    live: Option<Live>,
    /// The last two characters seen, as pdf.js's `twoLastChars` ring.
    two_last: [String; 2],
    two_last_pos: usize,
    /// Where the last visible glyph ended: pdf.js keeps this on the item
    /// object, which outlives a flush.
    prev_transform: Option<Matrix>,
    /// The metrics of the last pushed item: pdf.js's `textContentItem`
    /// object survives its flush (only `initialized` flips), so its height
    /// and thresholds stay readable after the item has been pushed.
    stale: Option<StaleMeta>,
    /// pdf.js's `nonProcessedArgs`: surplus arguments parked by the
    /// preprocessor and handed back to the operators that need them.
    non_processed: Vec<Arg>,
    /// Set while a page is being rendered rather than read: image XObjects
    /// are painted onto it instead of skipped.
    painter: Option<&'a mut super::pdf_render::Painter>,
}

impl<'a> Interpreter<'a> {
    fn new(pdf: &'a Pdf, page: &Page) -> Interpreter<'a> {
        Interpreter {
            pdf,
            view: page.view,
            resources: vec![page.resources.clone()],
            state: State::new(),
            stack: Vec::new(),
            fonts: FontReader::new(pdf),
            items: Vec::new(),
            live: None,
            two_last: [String::from(" "), String::from(" ")],
            two_last_pos: 0,
            prev_transform: None,
            stale: None,
            non_processed: Vec::new(),
            painter: None,
        }
    }

    fn run(&mut self, contents: &[u8]) -> Result<(), ResumeError> {
        let mut lexer = Lexer::new(contents, true);
        let mut args: Vec<Arg> = Vec::new();
        let mut arrays: Vec<Vec<Arg>> = Vec::new();
        loop {
            let token = lexer.get_obj()?;
            match token {
                Token::Eof => break,
                // `[` opens an array; every token until its `]` belongs to
                // the array, not to the operator's argument list.
                Token::Punct("[") => arrays.push(Vec::new()),
                Token::Punct("]") => {
                    if let Some(inner) = arrays.pop() {
                        let value = Arg::Array(inner);
                        match arrays.last_mut() {
                            Some(open) => open.push(value),
                            None => args.push(value),
                        }
                    }
                }
                Token::Cmd(name) => {
                    // The preprocessor keeps exactly `numArgs` arguments for
                    // a fixed-arity operator: surpluses move to the parked
                    // list, shortages are taken back from it, and a command
                    // that still has too few is skipped.
                    if let Some((num_args, variable)) = command_arity(&name) {
                        if !variable {
                            while args.len() > num_args {
                                let front = args.remove(0);
                                self.non_processed.push(front);
                            }
                            while args.len() < num_args {
                                match self.non_processed.pop() {
                                    Some(value) => args.insert(0, value),
                                    None => break,
                                }
                            }
                            if args.len() < num_args {
                                args.clear(); // pdf.js warns and skips
                                continue;
                            }
                        }
                        let taken = std::mem::take(&mut args);
                        self.command(&name, taken)?;
                    }
                    // An unknown command keeps its arguments, as pdf.js
                    // warns and moves on.
                }
                Token::Punct(_) => {}
                Token::Int(value) => push_arg(&mut args, &mut arrays, Arg::Int(value)),
                Token::Real(value) => push_arg(&mut args, &mut arrays, Arg::Real(value)),
                Token::Name(name) => push_arg(&mut args, &mut arrays, Arg::Name(name)),
                Token::Str(bytes) => push_arg(&mut args, &mut arrays, Arg::Str(bytes)),
                Token::Bool(value) => push_arg(&mut args, &mut arrays, Arg::Bool(value)),
                Token::Null => push_arg(&mut args, &mut arrays, Arg::Null),
            }
        }
        Ok(())
    }

    fn command(&mut self, name: &str, args: Vec<Arg>) -> Result<(), ResumeError> {
        match name {
            "q" => self.stack.push(self.state.clone()),
            "Q" => {
                if let Some(restored) = self.stack.pop() {
                    let before = (
                        self.state.font_key,
                        self.state.font_size,
                        self.state.loaded_name.clone(),
                    );
                    self.state = restored;
                    let after = (
                        self.state.font_key,
                        self.state.font_size,
                        self.state.loaded_name.clone(),
                    );
                    if before != after {
                        self.flush();
                    }
                }
            }
            "cm" if args.len() >= 6 => {
                let matrix = matrix_of(&args);
                self.state.ctm = transform(&matrix, &self.state.ctm);
            }
            "BT" => {
                self.state.text_matrix = IDENTITY;
                self.state.text_line_matrix = IDENTITY;
            }
            "ET" => {}
            "Td" if args.len() >= 2 => {
                let (x, y) = (args[0].number(), args[1].number());
                self.state.translate_text_line_matrix(x, y);
                self.state.text_matrix = self.state.text_line_matrix;
            }
            "TD" if args.len() >= 2 => {
                let (x, y) = (args[0].number(), args[1].number());
                self.state.leading = -y;
                self.state.translate_text_line_matrix(x, y);
                self.state.text_matrix = self.state.text_line_matrix;
            }
            "Tm" if args.len() >= 6 => {
                let matrix = matrix_of(&args);
                self.state.text_matrix = matrix;
                self.state.text_line_matrix = matrix;
                self.update_advance_scale();
            }
            "T*" => self.state.carriage_return(),
            "TL" if !args.is_empty() => self.state.leading = args[0].number(),
            "Tc" if !args.is_empty() => self.state.char_spacing = args[0].number(),
            "Tw" if !args.is_empty() => self.state.word_spacing = args[0].number(),
            "Tz" if !args.is_empty() => self.state.text_h_scale = args[0].number() / 100.0,
            "Tr" | "Ts" if !args.is_empty() => {
                let value = args[0].number();
                if name == "Ts" {
                    self.state.text_rise = value;
                }
            }
            "Tf" if args.len() >= 2 => {
                let size = args[1].number();
                let font_name = args[0].name().to_string();
                let resources = self.resources.last().cloned().unwrap_or_default();
                let key = match resources.get("Font").and_then(|fonts| match fonts {
                    Obj::Dict(fonts) => fonts.get(&font_name),
                    _ => None,
                }) {
                    Some(Obj::Ref(number, gen)) => Some((*number, *gen)),
                    _ => None,
                };
                // `setFont` ends the item, but only when the font or its
                // size actually changed.
                if self.state.font_key != key || self.state.font_size != size {
                    self.flush();
                }
                let font = self.fonts.load(&resources, &font_name);
                self.set_font(font, key, size);
            }
            "Tj" => {
                if let Some(bytes) = args.first().and_then(text_bytes) {
                    self.show_text(&bytes, 0.0);
                }
            }
            "TJ" => {
                if let Some(Arg::Array(items)) = args.first() {
                    self.show_spaced_text(items);
                }
            }
            "'" => {
                if let Some(bytes) = args.first().and_then(text_bytes) {
                    self.state.carriage_return();
                    self.show_text(&bytes, 0.0);
                }
            }
            "\"" if args.len() >= 3 => {
                self.state.word_spacing = args[0].number();
                self.state.char_spacing = args[1].number();
                if let Some(bytes) = args[2].text_bytes_ref() {
                    self.state.carriage_return();
                    self.show_text(&bytes, 0.0);
                }
            }
            "gs" => {
                if let Some(name) = args.first() {
                    self.set_gstate(name.name());
                }
            }
            "g" | "G" => {
                if let Some(value) = args.first() {
                    let gray = value.number();
                    self.state.fill = [gray, gray, gray];
                }
            }
            "rg" | "RG" => {
                if args.len() >= 3 {
                    self.state.fill = [
                        args[args.len() - 3].number(),
                        args[args.len() - 2].number(),
                        args[args.len() - 1].number(),
                    ];
                }
            }
            "k" | "K" => {
                if args.len() >= 4 {
                    let at = args.len() - 4;
                    let (c, m, y, k) = (
                        args[at].number(),
                        args[at + 1].number(),
                        args[at + 2].number(),
                        args[at + 3].number(),
                    );
                    self.state.fill = [
                        (1.0 - (c + k).min(1.0)).clamp(0.0, 1.0),
                        (1.0 - (m + k).min(1.0)).clamp(0.0, 1.0),
                        (1.0 - (y + k).min(1.0)).clamp(0.0, 1.0),
                    ];
                }
            }
            "sc" | "SC" | "scn" | "SCN" => {
                // With no colour space loaded the default is Device*, so the
                // argument count alone says what the numbers mean.
                match args.len() {
                    1 => {
                        let gray = args[0].number();
                        self.state.fill = [gray, gray, gray];
                    }
                    3 => {
                        self.state.fill = [args[0].number(), args[1].number(), args[2].number()];
                    }
                    4 => {
                        let (c, m, y, k) = (
                            args[0].number(),
                            args[1].number(),
                            args[2].number(),
                            args[3].number(),
                        );
                        self.state.fill = [
                            (1.0 - (c + k).min(1.0)).clamp(0.0, 1.0),
                            (1.0 - (m + k).min(1.0)).clamp(0.0, 1.0),
                            (1.0 - (y + k).min(1.0)).clamp(0.0, 1.0),
                        ];
                    }
                    _ => {}
                }
            }
            "Do" => {
                if let Some(name) = args.first() {
                    self.paint_xobject(name.name())?;
                }
            }
            "BMC" | "BDC" | "EMC" => self.flush(),
            "BI" => {} // inline images: the lexer's junk args clear at `EI`
            _ => {}
        }
        Ok(())
    }

    fn set_font(&mut self, font: Option<Font>, key: Option<(u32, u16)>, size: f64) {
        self.state.font_size = size;
        self.state.font_key = key;
        self.state.font = font;
        self.state.loaded_name = key
            .map(|(number, gen)| format!("g_{number}_{gen}"))
            .unwrap_or_default();
    }

    /// `gs`: an ExtGState may carry its own `/Font`.
    fn set_gstate(&mut self, name: &str) {
        let resources = self.resources.last().cloned().unwrap_or_default();
        let Some(Obj::Dict(ext)) = resources.get("ExtGState") else {
            return;
        };
        let Some(Obj::Dict(gstate)) = ext.get(name) else {
            return;
        };
        let Some(Obj::Array(font_entry)) = gstate.get("Font") else {
            return;
        };
        if font_entry.len() < 2 {
            return;
        }
        self.flush();
        let size = obj_number(&font_entry[1]);
        let key = match &font_entry[0] {
            Obj::Ref(number, gen) => Some((*number, *gen)),
            _ => None,
        };
        let font = key.and_then(|key| self.fonts.load_ref(key));
        self.set_font(font, key, size);
    }

    /// `Do`: a Form XObject is more content, under its own matrix and
    /// resources; anything else has no text.
    fn paint_xobject(&mut self, name: &str) -> Result<(), ResumeError> {
        self.flush();
        let resources = self.resources.last().cloned().unwrap_or_default();
        let Some(Obj::Dict(xobjects)) = resources.get("XObject") else {
            return Ok(());
        };
        let Some(reference) = (match xobjects.get(name) {
            Some(Obj::Ref(number, gen)) => Some((*number, *gen)),
            _ => None,
        }) else {
            return Ok(());
        };
        let object = self.pdf.fetch(reference.0, reference.1)?;
        let Obj::Stream(dict, raw) = object else {
            return Ok(());
        };
        if matches!(dict.get("Subtype"), Some(Obj::Name(subtype)) if subtype == "Image") {
            if let Some(painter) = self.painter.as_mut() {
                let pdf = self.pdf;
                let ctm = self.state.ctm;
                let fill = self.state.fill;
                painter.paint_image(pdf, &dict, &raw, &ctm, fill);
            }
            return Ok(());
        }
        if !matches!(dict.get("Subtype"), Some(Obj::Name(subtype)) if subtype == "Form") {
            return Ok(());
        }
        let saved_state = self.state.clone();
        if let Some(Obj::Array(items)) = dict.get("Matrix") {
            if items.len() == 6 {
                let matrix = matrix_of_objs(items);
                self.state.ctm = transform(&matrix, &self.state.ctm);
            }
        }
        let form_resources = match dict.get("Resources") {
            Some(Obj::Dict(form)) => form.clone(),
            Some(Obj::Ref(number, gen)) => match self.pdf.fetch(*number, *gen) {
                Ok(Obj::Dict(form)) => form,
                _ => resources.clone(),
            },
            _ => resources.clone(),
        };
        let contents = super::pdf_read::stream_data(&dict, &raw)?;
        // The form is a fresh getTextContent scope: its own text item, its
        // own position memory, its own two-character ring.
        let saved_prev = self.prev_transform.take();
        let saved_stale = self.stale.take();
        let saved_ring =
            std::mem::replace(&mut self.two_last, [String::from(" "), String::from(" ")]);
        let saved_ring_pos = std::mem::replace(&mut self.two_last_pos, 0);
        self.resources.push(form_resources);
        let result = self.run(&contents);
        self.flush(); // the form's last chunk, as its getTextContent ends
        self.prev_transform = saved_prev;
        self.stale = saved_stale;
        self.two_last = saved_ring;
        self.two_last_pos = saved_ring_pos;
        self.resources.pop();
        self.state = saved_state;
        result
    }

    /// `updateAdvanceScale`, after a `Tm` changes the scale.
    fn update_advance_scale(&mut self) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        let line = hypot2(
            self.state.text_line_matrix[0],
            self.state.text_line_matrix[1],
        );
        let ctm = hypot2(self.state.ctm[0], self.state.ctm[1]);
        let scale = ctm * line;
        if (scale - live.text_advance_scale).abs() < f64::EPSILON {
            return;
        }
        live.total_width += live.width * live.text_advance_scale;
        live.width = 0.0;
        live.text_advance_scale = scale;
    }

    /// `showSpacedText`: strings separated by kerning numbers.
    fn show_spaced_text(&mut self, items: &[Arg]) {
        let space_factor = -self.state.font_size / 1000.0;
        let mut buffer: Vec<u8> = Vec::new();
        for item in items {
            match item {
                Arg::Str(bytes) => buffer.extend_from_slice(bytes),
                Arg::Int(value) if *value != 0 => {
                    let bytes = std::mem::take(&mut buffer);
                    self.show_text(&bytes, *value as f64 * space_factor);
                }
                Arg::Real(value) if *value != 0.0 => {
                    let bytes = std::mem::take(&mut buffer);
                    self.show_text(&bytes, *value * space_factor);
                }
                _ => {}
            }
        }
        if !buffer.is_empty() {
            self.show_text(&buffer, 0.0);
        }
    }

    /// `buildTextContentItem`: every glyph of one shown string.
    fn show_text(&mut self, bytes: &[u8], extra_spacing: f64) {
        if self.state.font.is_none() {
            // `ensureStateFont` with `ignoreErrors`: warn and skip.
            return;
        }
        let glyphs = self
            .state
            .font
            .as_mut()
            .expect("checked above")
            .chars_to_glyphs(bytes);
        let scale = self
            .state
            .font
            .as_ref()
            .expect("checked above")
            .font_matrix()[0]
            * self.state.font_size;
        let count = glyphs.len();
        for (index, glyph) in glyphs.into_iter().enumerate() {
            if glyph.invisible {
                continue;
            }
            let mut char_spacing = self.state.char_spacing
                + if index + 1 == count {
                    extra_spacing
                } else {
                    0.0
                };
            let scaled_dim = glyph.width as f64 * scale;
            if glyph.whitespace {
                // The space is not pushed: it moves the cursor and waits
                // for the next visible glyph to decide where it lands.
                char_spacing += scaled_dim + self.state.word_spacing;
                let hscale = self.state.text_h_scale;
                self.state.translate_text_matrix(char_spacing * hscale, 0.0);
                self.save_last_char(" ");
                continue;
            }
            if !glyph.zero_width_mark && !self.compare_with_last_position(scaled_dim) {
                let hscale = self.state.text_h_scale;
                self.state.translate_text_matrix(scaled_dim * hscale, 0.0);
                continue;
            }
            self.ensure_item();
            let mut scaled_dim = scaled_dim;
            if glyph.zero_width_mark {
                scaled_dim = 0.0;
            }
            scaled_dim *= self.state.text_h_scale;
            self.state.translate_text_matrix(scaled_dim, 0.0);
            if let Some(live) = self.live.as_mut() {
                live.width += scaled_dim;
            }
            if scaled_dim != 0.0 {
                self.prev_transform = Some(self.state.current_text_transform());
            }
            let inserted = self.save_last_char(&glyph.unicode);
            if let Some(live) = self.live.as_mut() {
                if inserted {
                    live.str.push(String::from(" "));
                }
                live.str.push(glyph.unicode);
            }
            if char_spacing != 0.0 {
                let hscale = self.state.text_h_scale;
                self.state.translate_text_matrix(char_spacing * hscale, 0.0);
            }
        }
    }

    /// `saveLastChar`: true when the two chars before this one are a
    /// non-whitespace followed by a whitespace — a space belongs here.
    fn save_last_char(&mut self, char: &str) -> bool {
        let next = (self.two_last_pos + 1) % 2;
        let ret = self.two_last[self.two_last_pos] != " " && self.two_last[next] == " ";
        self.two_last[self.two_last_pos] = char.to_string();
        self.two_last_pos = next;
        ret
    }

    fn should_add_whitespace(&self) -> bool {
        let next = (self.two_last_pos + 1) % 2;
        self.two_last[self.two_last_pos] != " " && self.two_last[next] == " "
    }

    fn reset_last_chars(&mut self) {
        self.two_last[0] = String::from(" ");
        self.two_last[1] = String::from(" ");
        self.two_last_pos = 0;
    }

    /// `compareWithLastPosition`: is the glyph still on this item's line,
    /// and did the cursor move far enough to mean a space?
    fn compare_with_last_position(&mut self, glyph_width: f64) -> bool {
        let current = self.state.current_text_transform();
        let (pos_x, pos_y) = (current[4], current[5]);
        if pos_x + glyph_width < self.view[0]
            || pos_x > self.view[2]
            || pos_y < self.view[1]
            || pos_y > self.view[3]
        {
            return false;
        }
        let Some(prev) = self.prev_transform else {
            return true;
        };
        let (mut last_x, mut last_y) = (prev[4], prev[5]);
        if last_x == pos_x && last_y == pos_y {
            return true;
        }
        let (mut pos_x, mut pos_y) = (pos_x, pos_y);
        let rotate = if current[0] != 0.0 && current[1] == 0.0 && current[2] == 0.0 {
            if current[0] > 0.0 {
                0
            } else {
                180
            }
        } else if current[1] != 0.0 && current[0] == 0.0 && current[3] == 0.0 {
            if current[1] > 0.0 {
                90
            } else {
                270
            }
        } else {
            -1
        };
        match rotate {
            0 => {}
            90 => {
                std::mem::swap(&mut pos_x, &mut pos_y);
                std::mem::swap(&mut last_x, &mut last_y);
            }
            180 => {
                pos_x = -pos_x;
                pos_y = -pos_y;
                last_x = -last_x;
                last_y = -last_y;
            }
            270 => {
                pos_x = -pos_y;
                pos_y = pos_x; // matches pdf.js's parallel assignment order
                last_x = -last_y;
                last_y = last_x;
            }
            _ => {
                let inv = apply_inverse_rotation(pos_x, pos_y, &current);
                pos_x = inv[0];
                pos_y = inv[1];
                let inv = apply_inverse_rotation(last_x, last_y, &prev);
                last_x = inv[0];
                last_y = inv[1];
            }
        }
        let scale = self
            .live
            .as_ref()
            .map(|live| live.text_advance_scale)
            .unwrap_or(1.0);
        let advance_x = (pos_x - last_x) / scale;
        let advance_y = pos_y - last_y;
        let meta = self
            .live
            .as_ref()
            .map(|live| StaleMeta {
                width: live.width,
                height: live.height,
                not_a_space: live.not_a_space,
                tracking_space_min: live.tracking_space_min,
                negative_space_max: live.negative_space_max,
            })
            .or(self.stale)
            .expect("prev transform implies an item");
        let (orientation, height, not_a_space, tracking_space_min, negative_space_max) = (
            meta.width.signum(),
            meta.height,
            meta.not_a_space,
            meta.tracking_space_min,
            meta.negative_space_max,
        );
        if advance_x < orientation * negative_space_max {
            if advance_y.abs() > 0.5 * height {
                self.append_eol();
            } else {
                self.reset_last_chars();
                self.flush();
            }
            return true;
        }
        if advance_y.abs() > height {
            self.append_eol();
            return true;
        }
        if advance_x <= orientation * not_a_space {
            self.reset_last_chars();
        }
        if advance_x <= orientation * tracking_space_min {
            if self.should_add_whitespace() {
                self.reset_last_chars();
                self.flush();
                let width = advance_x.abs();
                self.push_whitespace(width, 0.0, None);
            } else if let Some(live) = self.live.as_mut() {
                live.width += advance_x;
            }
        } else if !self.add_fake_spaces(advance_x) {
            let empty = self
                .live
                .as_ref()
                .map(|live| live.str.is_empty())
                .unwrap_or(true);
            if empty {
                self.reset_last_chars();
                let width = advance_x.abs();
                self.push_whitespace(width, 0.0, None);
            } else if let Some(live) = self.live.as_mut() {
                live.width += advance_x;
            }
        }
        let height_shift = {
            let height = self
                .live
                .as_ref()
                .map(|live| live.height)
                .or(self.stale.map(|meta| meta.height))
                .unwrap_or(0.0);
            advance_y.abs() > height * VERTICAL_SHIFT_RATIO
        };
        if height_shift {
            self.flush();
        }
        true
    }

    /// `addFakeSpaces`: an in-flow gap becomes a space in this item, a
    /// wider one ends it and stands alone.
    fn add_fake_spaces(&mut self, width: f64) -> bool {
        let (min, max, orientation) = {
            let live = self.live.as_ref().expect("called on an item");
            (
                live.space_in_flow_min,
                live.space_in_flow_max,
                live.width.signum(),
            )
        };
        if orientation * min <= width && width <= orientation * max {
            if self.live.is_some() {
                self.reset_last_chars();
                if let Some(live) = self.live.as_mut() {
                    live.str.push(String::from(" "));
                }
            }
            return false;
        }
        let transform = self
            .prev_transform
            .or_else(|| Some(self.state.current_text_transform()));
        self.flush();
        self.reset_last_chars();
        self.push_whitespace(width.abs(), 0.0, transform);
        true
    }

    fn ensure_item(&mut self) {
        if self.live.is_some() {
            return;
        }
        let trm = self.state.current_text_transform();
        let height = hypot2(trm[2], trm[3]);
        let line = hypot2(
            self.state.text_line_matrix[0],
            self.state.text_line_matrix[1],
        );
        let ctm = hypot2(self.state.ctm[0], self.state.ctm[1]);
        let font_size = self.state.font_size;
        self.live = Some(Live {
            transform: trm,
            str: Vec::new(),
            width: 0.0,
            total_width: 0.0,
            height,
            total_height: height,
            has_eol: false,
            text_advance_scale: ctm * line,
            not_a_space: font_size * NOT_A_SPACE_FACTOR,
            tracking_space_min: font_size * TRACKING_SPACE_FACTOR,
            negative_space_max: font_size * NEGATIVE_SPACE_FACTOR,
            space_in_flow_min: font_size * SPACE_IN_FLOW_MIN_FACTOR,
            space_in_flow_max: font_size * SPACE_IN_FLOW_MAX_FACTOR,
        });
    }

    fn flush(&mut self) {
        let Some(mut live) = self.live.take() else {
            return;
        };
        self.stale = Some(StaleMeta {
            width: live.width,
            height: live.height,
            not_a_space: live.not_a_space,
            tracking_space_min: live.tracking_space_min,
            negative_space_max: live.negative_space_max,
        });
        live.total_width += live.width * live.text_advance_scale;
        let mut text = live.str.join("");
        text = crate::unicode::nfkc(&text);
        self.items.push(TextItem {
            str: text,
            transform: Some(live.transform),
            width: live.total_width.abs(),
            height: live.total_height.abs(),
            has_eol: live.has_eol,
        });
    }

    fn append_eol(&mut self) {
        self.reset_last_chars();
        if self.live.is_some() {
            if let Some(live) = self.live.as_mut() {
                live.has_eol = true;
            }
            self.flush();
        } else {
            let transform = self.state.current_text_transform();
            self.items.push(TextItem {
                str: String::new(),
                transform: Some(transform),
                width: 0.0,
                height: 0.0,
                has_eol: true,
            });
        }
    }

    fn push_whitespace(&mut self, width: f64, height: f64, transform: Option<Matrix>) {
        let transform = transform.or(self.prev_transform);
        self.items.push(TextItem {
            str: String::from(" "),
            transform,
            width,
            height,
            has_eol: false,
        });
    }
}

/// `EvaluatorPreprocessor.opMap`: every command's argument count, and
/// whether it takes a variable number. `None` means the command is not in
/// the map at all.
fn command_arity(name: &str) -> Option<(usize, bool)> {
    Some(match name {
        "w" | "J" | "j" | "M" | "ri" | "i" | "gs" | "Tc" | "Tw" | "Tz" | "TL" | "Tr" | "Ts"
        | "CS" | "cs" | "G" | "g" | "sh" | "Do" | "MP" | "BMC" | "EI" => (1, false),
        "d" | "Td" | "TD" | "Tf" | "DP" | "BDC" | "RG" | "rg" => (2, false),
        "cm" | "Tm" | "d1" | "K" | "k" => (6, false),
        "m" | "l" | "re" => (2, false),
        "c" => (6, false),
        "v" | "y" => (4, false),
        "q" | "Q" | "h" | "S" | "s" | "f" | "F" | "B" | "b" | "n" | "W" | "BT" | "ET" | "BI"
        | "ID" | "BX" | "EX" | "EMC" | "T*" => (0, false),
        "Tj" | "TJ" | "'" => (1, false),
        "\"" => (3, false),
        "d0" => (2, false),
        "SC" | "sc" => (4, false),
        "SCN" | "scn" => (33, true),
        _ => return None,
    })
}

/// A value token goes into the open array when there is one, and into the
/// operator's argument list otherwise.
fn push_arg(args: &mut Vec<Arg>, arrays: &mut [Vec<Arg>], value: Arg) {
    match arrays.last_mut() {
        Some(open) => open.push(value),
        None => args.push(value),
    }
}

fn matrix_of(args: &[Arg]) -> Matrix {
    [
        args[0].number(),
        args[1].number(),
        args[2].number(),
        args[3].number(),
        args[4].number(),
        args[5].number(),
    ]
}

fn matrix_of_objs(items: &[Obj]) -> Matrix {
    let mut matrix = IDENTITY;
    for (slot, item) in items.iter().enumerate().take(6) {
        matrix[slot] = match item {
            Obj::Int(value) => *value as f64,
            Obj::Real(value) => *value,
            _ => 0.0,
        };
    }
    matrix
}

fn text_bytes(arg: &Arg) -> Option<Vec<u8>> {
    match arg {
        Arg::Str(bytes) => Some(bytes.clone()),
        _ => None,
    }
}

impl Arg {
    fn text_bytes_ref(&self) -> Option<Vec<u8>> {
        text_bytes(self)
    }
}

fn obj_number(obj: &Obj) -> f64 {
    match obj {
        Obj::Int(value) => *value as f64,
        Obj::Real(value) => *value,
        _ => 0.0,
    }
}

fn hypot2(a: f64, b: f64) -> f64 {
    (a * a + b * b).sqrt()
}

fn apply_inverse_rotation(x: f64, y: f64, matrix: &Matrix) -> [f64; 2] {
    let scale = hypot2(matrix[0], matrix[1]);
    [
        (matrix[0] * x + matrix[1] * y) / scale,
        (matrix[2] * x + matrix[3] * y) / scale,
    ]
}
