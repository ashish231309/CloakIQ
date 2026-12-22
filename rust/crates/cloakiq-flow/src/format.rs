//! Turning what a model wrote into what the interface draws.
//!
//! The Electron app renders answers as markdown. Slint's text does not, so
//! the little that matters in an interview answer is done here: fenced code
//! is set apart in a block of its own, and the markers of headings, bold
//! text and inline code are taken off the prose.

/// One piece of an answer: prose, or code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub code: bool,
    pub text: String,
}

/// The blocks of an answer, in order. A fence that has not been closed yet
/// (the answer is still being written) leaves its code as the last block.
pub fn blocks(answer: &str) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut code = false;
    let mut current = String::new();
    for line in answer.lines() {
        if line.trim_start().starts_with("```") {
            if !current.is_empty() {
                out.push(Block {
                    code,
                    text: std::mem::take(&mut current),
                });
            }
            code = !code;
            continue;
        }
        if !current.is_empty() {
            current.push('\n');
        }
        if code {
            current.push_str(line);
        } else {
            current.push_str(&plain(line));
        }
    }
    if !current.is_empty() {
        out.push(Block {
            code,
            text: current,
        });
    }
    out
}

/// One line of prose without its markdown markers.
fn plain(line: &str) -> String {
    let trimmed = line.trim_start();
    let body = if trimmed.starts_with('#') {
        trimmed.trim_start_matches('#').trim_start()
    } else {
        trimmed
    };
    body.replace("**", "").replace('`', "")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(code: bool, text: &str) -> Block {
        Block {
            code,
            text: text.to_string(),
        }
    }

    #[test]
    fn prose_is_one_block_and_keeps_its_lines() {
        assert_eq!(
            blocks("First point.\nSecond point."),
            vec![block(false, "First point.\nSecond point.")]
        );
    }

    #[test]
    fn code_is_kept_as_it_was_written() {
        let answer = "Use this:\n```python\ndef f(x):\n    return x ** 2\n```\nThat is all.";
        assert_eq!(
            blocks(answer),
            vec![
                block(false, "Use this:"),
                block(true, "def f(x):\n    return x ** 2"),
                block(false, "That is all."),
            ]
        );
    }

    #[test]
    fn markers_come_off_the_prose_only() {
        let answer = "## Approach\n**Two** passes with `O(n)` each.";
        assert_eq!(
            blocks(answer),
            vec![block(false, "Approach\nTwo passes with O(n) each.")]
        );
        // The same markers inside code are code.
        assert_eq!(
            blocks("```\n## not a heading\n```"),
            vec![block(true, "## not a heading")]
        );
    }

    #[test]
    fn a_fence_that_is_still_open_ends_the_answer_as_code() {
        assert_eq!(
            blocks("Here:\n```js\nconst a = 1;"),
            vec![block(false, "Here:"), block(true, "const a = 1;")]
        );
    }

    #[test]
    fn nothing_is_written_for_nothing() {
        assert!(blocks("").is_empty());
        assert!(blocks("```\n```").is_empty());
    }
}
