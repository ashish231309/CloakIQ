//! CCITT group 3/4 fax: the coding a scanned page's image stream often
//! carries. A direct port of pdf.js's `CCITTFaxDecoder` (from
//! `pdf.worker.mjs`) so the bytes a page paints match the Electron app's.

/// Table codes for "an end-of-line marker" and "the stream ran dry".
const EOL: i32 = -2;
const EOF: i32 = -1;

/// Two-dimensional mode codes.
const PASS: i32 = 0;
const HORIZ: i32 = 1;
const VERT0: i32 = 2;
const VERT_R1: i32 = 3;
const VERT_L1: i32 = 4;
const VERT_R2: i32 = 5;
const VERT_L2: i32 = 6;
const VERT_R3: i32 = 7;
const VERT_L3: i32 = 8;

const TWO_DIM_TABLE: [[i32; 2]; 128] = [
    [-1, -1],
    [-1, -1],
    [7, 8],
    [7, 7],
    [6, 6],
    [6, 6],
    [6, 5],
    [6, 5],
    [4, 0],
    [4, 0],
    [4, 0],
    [4, 0],
    [4, 0],
    [4, 0],
    [4, 0],
    [4, 0],
    [3, 1],
    [3, 1],
    [3, 1],
    [3, 1],
    [3, 1],
    [3, 1],
    [3, 1],
    [3, 1],
    [3, 1],
    [3, 1],
    [3, 1],
    [3, 1],
    [3, 1],
    [3, 1],
    [3, 1],
    [3, 1],
    [3, 4],
    [3, 4],
    [3, 4],
    [3, 4],
    [3, 4],
    [3, 4],
    [3, 4],
    [3, 4],
    [3, 4],
    [3, 4],
    [3, 4],
    [3, 4],
    [3, 4],
    [3, 4],
    [3, 4],
    [3, 4],
    [3, 3],
    [3, 3],
    [3, 3],
    [3, 3],
    [3, 3],
    [3, 3],
    [3, 3],
    [3, 3],
    [3, 3],
    [3, 3],
    [3, 3],
    [3, 3],
    [3, 3],
    [3, 3],
    [3, 3],
    [3, 3],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
    [1, 2],
];

const WHITE_TABLE_1: [[i32; 2]; 32] = [
    [-1, -1],
    [12, EOL],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [11, 1792],
    [11, 1792],
    [12, 1984],
    [12, 2048],
    [12, 2112],
    [12, 2176],
    [12, 2240],
    [12, 2304],
    [11, 1856],
    [11, 1856],
    [11, 1920],
    [11, 1920],
    [12, 2368],
    [12, 2432],
    [12, 2496],
    [12, 2560],
];

const WHITE_TABLE_2: [[i32; 2]; 512] = [
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [8, 29],
    [8, 29],
    [8, 30],
    [8, 30],
    [8, 45],
    [8, 45],
    [8, 46],
    [8, 46],
    [7, 22],
    [7, 22],
    [7, 22],
    [7, 22],
    [7, 23],
    [7, 23],
    [7, 23],
    [7, 23],
    [8, 47],
    [8, 47],
    [8, 48],
    [8, 48],
    [6, 13],
    [6, 13],
    [6, 13],
    [6, 13],
    [6, 13],
    [6, 13],
    [6, 13],
    [6, 13],
    [7, 20],
    [7, 20],
    [7, 20],
    [7, 20],
    [8, 33],
    [8, 33],
    [8, 34],
    [8, 34],
    [8, 35],
    [8, 35],
    [8, 36],
    [8, 36],
    [8, 37],
    [8, 37],
    [8, 38],
    [8, 38],
    [7, 19],
    [7, 19],
    [7, 19],
    [7, 19],
    [8, 31],
    [8, 31],
    [8, 32],
    [8, 32],
    [6, 1],
    [6, 1],
    [6, 1],
    [6, 1],
    [6, 1],
    [6, 1],
    [6, 1],
    [6, 1],
    [6, 12],
    [6, 12],
    [6, 12],
    [6, 12],
    [6, 12],
    [6, 12],
    [6, 12],
    [6, 12],
    [8, 53],
    [8, 53],
    [8, 54],
    [8, 54],
    [7, 26],
    [7, 26],
    [7, 26],
    [7, 26],
    [8, 39],
    [8, 39],
    [8, 40],
    [8, 40],
    [8, 41],
    [8, 41],
    [8, 42],
    [8, 42],
    [8, 43],
    [8, 43],
    [8, 44],
    [8, 44],
    [7, 21],
    [7, 21],
    [7, 21],
    [7, 21],
    [7, 28],
    [7, 28],
    [7, 28],
    [7, 28],
    [8, 61],
    [8, 61],
    [8, 62],
    [8, 62],
    [8, 63],
    [8, 63],
    [8, 0],
    [8, 0],
    [8, 320],
    [8, 320],
    [8, 384],
    [8, 384],
    [5, 10],
    [5, 10],
    [5, 10],
    [5, 10],
    [5, 10],
    [5, 10],
    [5, 10],
    [5, 10],
    [5, 10],
    [5, 10],
    [5, 10],
    [5, 10],
    [5, 10],
    [5, 10],
    [5, 10],
    [5, 10],
    [5, 11],
    [5, 11],
    [5, 11],
    [5, 11],
    [5, 11],
    [5, 11],
    [5, 11],
    [5, 11],
    [5, 11],
    [5, 11],
    [5, 11],
    [5, 11],
    [5, 11],
    [5, 11],
    [5, 11],
    [5, 11],
    [7, 27],
    [7, 27],
    [7, 27],
    [7, 27],
    [8, 59],
    [8, 59],
    [8, 60],
    [8, 60],
    [9, 1472],
    [9, 1536],
    [9, 1600],
    [9, 1728],
    [7, 18],
    [7, 18],
    [7, 18],
    [7, 18],
    [7, 24],
    [7, 24],
    [7, 24],
    [7, 24],
    [8, 49],
    [8, 49],
    [8, 50],
    [8, 50],
    [8, 51],
    [8, 51],
    [8, 52],
    [8, 52],
    [7, 25],
    [7, 25],
    [7, 25],
    [7, 25],
    [8, 55],
    [8, 55],
    [8, 56],
    [8, 56],
    [8, 57],
    [8, 57],
    [8, 58],
    [8, 58],
    [6, 192],
    [6, 192],
    [6, 192],
    [6, 192],
    [6, 192],
    [6, 192],
    [6, 192],
    [6, 192],
    [6, 1664],
    [6, 1664],
    [6, 1664],
    [6, 1664],
    [6, 1664],
    [6, 1664],
    [6, 1664],
    [6, 1664],
    [8, 448],
    [8, 448],
    [8, 512],
    [8, 512],
    [9, 704],
    [9, 768],
    [8, 640],
    [8, 640],
    [8, 576],
    [8, 576],
    [9, 832],
    [9, 896],
    [9, 960],
    [9, 1024],
    [9, 1088],
    [9, 1152],
    [9, 1216],
    [9, 1280],
    [9, 1344],
    [9, 1408],
    [7, 256],
    [7, 256],
    [7, 256],
    [7, 256],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 2],
    [4, 3],
    [4, 3],
    [4, 3],
    [4, 3],
    [4, 3],
    [4, 3],
    [4, 3],
    [4, 3],
    [4, 3],
    [4, 3],
    [4, 3],
    [4, 3],
    [4, 3],
    [4, 3],
    [4, 3],
    [4, 3],
    [4, 3],
    [4, 3],
    [4, 3],
    [4, 3],
    [4, 3],
    [4, 3],
    [4, 3],
    [4, 3],
    [4, 3],
    [4, 3],
    [4, 3],
    [4, 3],
    [4, 3],
    [4, 3],
    [4, 3],
    [4, 3],
    [5, 128],
    [5, 128],
    [5, 128],
    [5, 128],
    [5, 128],
    [5, 128],
    [5, 128],
    [5, 128],
    [5, 128],
    [5, 128],
    [5, 128],
    [5, 128],
    [5, 128],
    [5, 128],
    [5, 128],
    [5, 128],
    [5, 8],
    [5, 8],
    [5, 8],
    [5, 8],
    [5, 8],
    [5, 8],
    [5, 8],
    [5, 8],
    [5, 8],
    [5, 8],
    [5, 8],
    [5, 8],
    [5, 8],
    [5, 8],
    [5, 8],
    [5, 8],
    [5, 9],
    [5, 9],
    [5, 9],
    [5, 9],
    [5, 9],
    [5, 9],
    [5, 9],
    [5, 9],
    [5, 9],
    [5, 9],
    [5, 9],
    [5, 9],
    [5, 9],
    [5, 9],
    [5, 9],
    [5, 9],
    [6, 16],
    [6, 16],
    [6, 16],
    [6, 16],
    [6, 16],
    [6, 16],
    [6, 16],
    [6, 16],
    [6, 17],
    [6, 17],
    [6, 17],
    [6, 17],
    [6, 17],
    [6, 17],
    [6, 17],
    [6, 17],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 4],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [6, 14],
    [6, 14],
    [6, 14],
    [6, 14],
    [6, 14],
    [6, 14],
    [6, 14],
    [6, 14],
    [6, 15],
    [6, 15],
    [6, 15],
    [6, 15],
    [6, 15],
    [6, 15],
    [6, 15],
    [6, 15],
    [5, 64],
    [5, 64],
    [5, 64],
    [5, 64],
    [5, 64],
    [5, 64],
    [5, 64],
    [5, 64],
    [5, 64],
    [5, 64],
    [5, 64],
    [5, 64],
    [5, 64],
    [5, 64],
    [5, 64],
    [5, 64],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 7],
    [4, 7],
    [4, 7],
    [4, 7],
    [4, 7],
    [4, 7],
    [4, 7],
    [4, 7],
    [4, 7],
    [4, 7],
    [4, 7],
    [4, 7],
    [4, 7],
    [4, 7],
    [4, 7],
    [4, 7],
    [4, 7],
    [4, 7],
    [4, 7],
    [4, 7],
    [4, 7],
    [4, 7],
    [4, 7],
    [4, 7],
    [4, 7],
    [4, 7],
    [4, 7],
    [4, 7],
    [4, 7],
    [4, 7],
    [4, 7],
    [4, 7],
];

const BLACK_TABLE_1: [[i32; 2]; 128] = [
    [-1, -1],
    [-1, -1],
    [12, EOL],
    [12, EOL],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [11, 1792],
    [11, 1792],
    [11, 1792],
    [11, 1792],
    [12, 1984],
    [12, 1984],
    [12, 2048],
    [12, 2048],
    [12, 2112],
    [12, 2112],
    [12, 2176],
    [12, 2176],
    [12, 2240],
    [12, 2240],
    [12, 2304],
    [12, 2304],
    [11, 1856],
    [11, 1856],
    [11, 1856],
    [11, 1856],
    [11, 1920],
    [11, 1920],
    [11, 1920],
    [11, 1920],
    [12, 2368],
    [12, 2368],
    [12, 2432],
    [12, 2432],
    [12, 2496],
    [12, 2496],
    [12, 2560],
    [12, 2560],
    [10, 18],
    [10, 18],
    [10, 18],
    [10, 18],
    [10, 18],
    [10, 18],
    [10, 18],
    [10, 18],
    [12, 52],
    [12, 52],
    [13, 640],
    [13, 704],
    [13, 768],
    [13, 832],
    [12, 55],
    [12, 55],
    [12, 56],
    [12, 56],
    [13, 1280],
    [13, 1344],
    [13, 1408],
    [13, 1472],
    [12, 59],
    [12, 59],
    [12, 60],
    [12, 60],
    [13, 1536],
    [13, 1600],
    [11, 24],
    [11, 24],
    [11, 24],
    [11, 24],
    [11, 25],
    [11, 25],
    [11, 25],
    [11, 25],
    [13, 1664],
    [13, 1728],
    [12, 320],
    [12, 320],
    [12, 384],
    [12, 384],
    [12, 448],
    [12, 448],
    [13, 512],
    [13, 576],
    [12, 53],
    [12, 53],
    [12, 54],
    [12, 54],
    [13, 896],
    [13, 960],
    [13, 1024],
    [13, 1088],
    [13, 1152],
    [13, 1216],
    [10, 64],
    [10, 64],
    [10, 64],
    [10, 64],
    [10, 64],
    [10, 64],
    [10, 64],
    [10, 64],
];

const BLACK_TABLE_2: [[i32; 2]; 192] = [
    [8, 13],
    [8, 13],
    [8, 13],
    [8, 13],
    [8, 13],
    [8, 13],
    [8, 13],
    [8, 13],
    [8, 13],
    [8, 13],
    [8, 13],
    [8, 13],
    [8, 13],
    [8, 13],
    [8, 13],
    [8, 13],
    [11, 23],
    [11, 23],
    [12, 50],
    [12, 51],
    [12, 44],
    [12, 45],
    [12, 46],
    [12, 47],
    [12, 57],
    [12, 58],
    [12, 61],
    [12, 256],
    [10, 16],
    [10, 16],
    [10, 16],
    [10, 16],
    [10, 17],
    [10, 17],
    [10, 17],
    [10, 17],
    [12, 48],
    [12, 49],
    [12, 62],
    [12, 63],
    [12, 30],
    [12, 31],
    [12, 32],
    [12, 33],
    [12, 40],
    [12, 41],
    [11, 22],
    [11, 22],
    [8, 14],
    [8, 14],
    [8, 14],
    [8, 14],
    [8, 14],
    [8, 14],
    [8, 14],
    [8, 14],
    [8, 14],
    [8, 14],
    [8, 14],
    [8, 14],
    [8, 14],
    [8, 14],
    [8, 14],
    [8, 14],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 10],
    [7, 11],
    [7, 11],
    [7, 11],
    [7, 11],
    [7, 11],
    [7, 11],
    [7, 11],
    [7, 11],
    [7, 11],
    [7, 11],
    [7, 11],
    [7, 11],
    [7, 11],
    [7, 11],
    [7, 11],
    [7, 11],
    [7, 11],
    [7, 11],
    [7, 11],
    [7, 11],
    [7, 11],
    [7, 11],
    [7, 11],
    [7, 11],
    [7, 11],
    [7, 11],
    [7, 11],
    [7, 11],
    [7, 11],
    [7, 11],
    [7, 11],
    [7, 11],
    [9, 15],
    [9, 15],
    [9, 15],
    [9, 15],
    [9, 15],
    [9, 15],
    [9, 15],
    [9, 15],
    [12, 128],
    [12, 192],
    [12, 26],
    [12, 27],
    [12, 28],
    [12, 29],
    [11, 19],
    [11, 19],
    [11, 20],
    [11, 20],
    [12, 34],
    [12, 35],
    [12, 36],
    [12, 37],
    [12, 38],
    [12, 39],
    [11, 21],
    [11, 21],
    [12, 42],
    [12, 43],
    [10, 0],
    [10, 0],
    [10, 0],
    [10, 0],
    [7, 12],
    [7, 12],
    [7, 12],
    [7, 12],
    [7, 12],
    [7, 12],
    [7, 12],
    [7, 12],
    [7, 12],
    [7, 12],
    [7, 12],
    [7, 12],
    [7, 12],
    [7, 12],
    [7, 12],
    [7, 12],
    [7, 12],
    [7, 12],
    [7, 12],
    [7, 12],
    [7, 12],
    [7, 12],
    [7, 12],
    [7, 12],
    [7, 12],
    [7, 12],
    [7, 12],
    [7, 12],
    [7, 12],
    [7, 12],
    [7, 12],
    [7, 12],
];

const BLACK_TABLE_3: [[i32; 2]; 64] = [
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [-1, -1],
    [6, 9],
    [6, 8],
    [5, 7],
    [5, 7],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 6],
    [4, 5],
    [4, 5],
    [4, 5],
    [4, 5],
    [3, 1],
    [3, 1],
    [3, 1],
    [3, 1],
    [3, 1],
    [3, 1],
    [3, 1],
    [3, 1],
    [3, 4],
    [3, 4],
    [3, 4],
    [3, 4],
    [3, 4],
    [3, 4],
    [3, 4],
    [3, 4],
    [2, 3],
    [2, 3],
    [2, 3],
    [2, 3],
    [2, 3],
    [2, 3],
    [2, 3],
    [2, 3],
    [2, 3],
    [2, 3],
    [2, 3],
    [2, 3],
    [2, 3],
    [2, 3],
    [2, 3],
    [2, 3],
    [2, 2],
    [2, 2],
    [2, 2],
    [2, 2],
    [2, 2],
    [2, 2],
    [2, 2],
    [2, 2],
    [2, 2],
    [2, 2],
    [2, 2],
    [2, 2],
    [2, 2],
    [2, 2],
    [2, 2],
    [2, 2],
];

/// DecodeParms of a `/CCITTFaxDecode` stream, the fields pdf.js reads.
#[derive(Clone, Copy)]
pub(crate) struct Params {
    /// Negative = group 4, 0 = group 3 two-dimensional, positive = group 3
    /// with that many 1-D lines per every 2-D line.
    pub k: i32,
    pub end_of_line: bool,
    pub byte_align: bool,
    pub columns: usize,
    pub rows: usize,
    pub end_of_block: bool,
    pub black_is1: bool,
}

impl Default for Params {
    fn default() -> Params {
        Params {
            k: 0,
            end_of_line: false,
            byte_align: false,
            columns: 1728,
            rows: 0,
            end_of_block: true,
            black_is1: false,
        }
    }
}

/// Decodes a CCITT fax stream into packed bits, one bit per pixel, MSB first —
/// the sample stream an image XObject's color code then interprets.
pub(crate) fn decode(data: &[u8], params: &Params) -> Option<Vec<u8>> {
    let mut decoder = Decoder::new(data, *params);
    let mut out = Vec::new();
    while let Some(byte) = decoder.read_next_char() {
        out.push(byte);
        if out.len() > 64 << 20 {
            return None; // a stream that never ends is not a page
        }
    }
    Some(out)
}

struct Decoder<'a> {
    source: &'a [u8],
    pos: usize,
    encoding: i32,
    eoline: bool,
    byte_align: bool,
    columns: usize,
    rows: usize,
    eoblock: bool,
    black: bool,
    coding_line: Vec<usize>,
    ref_line: Vec<usize>,
    coding_pos: usize,
    row: usize,
    next_line_2d: bool,
    input_bits: u32,
    input_buf: u32,
    output_bits: usize,
    rows_done: bool,
    eof: bool,
    err: bool,
}

impl<'a> Decoder<'a> {
    fn new(source: &'a [u8], params: Params) -> Decoder<'a> {
        let columns = params.columns.max(1);
        let mut decoder = Decoder {
            source,
            pos: 0,
            encoding: params.k,
            eoline: params.end_of_line,
            byte_align: params.byte_align,
            columns,
            rows: params.rows,
            eoblock: params.end_of_block,
            black: params.black_is1,
            coding_line: vec![0; columns + 1],
            ref_line: vec![0; columns + 2],
            coding_pos: 0,
            row: 0,
            next_line_2d: params.k < 0,
            input_bits: 0,
            input_buf: 0,
            output_bits: 0,
            rows_done: false,
            eof: false,
            err: false,
        };
        decoder.coding_line[0] = columns;
        // Up-front end-of-line markers, then group 3's per-line 2-D flag.
        loop {
            let code1 = decoder.look_bits(12);
            if code1 != 0 {
                if code1 == 1 {
                    decoder.eat_bits(12);
                }
                break;
            }
            decoder.eat_bits(1);
        }
        if decoder.encoding > 0 {
            decoder.next_line_2d = decoder.look_bits(1) == 0;
            decoder.eat_bits(1);
        }
        decoder
    }

    /// The next output byte, or `None` once the stream is done — pdf.js's
    /// `readNextChar` returning -1.
    fn read_next_char(&mut self) -> Option<u8> {
        if self.eof {
            return None;
        }
        let columns = self.columns;
        if self.output_bits == 0 {
            if self.rows_done {
                self.eof = true;
            }
            if self.eof {
                return None;
            }
            self.err = false;
            if self.next_line_2d {
                let mut i = 0;
                while self.coding_line[i] < columns {
                    self.ref_line[i] = self.coding_line[i];
                    i += 1;
                }
                self.ref_line[i] = columns;
                i += 1;
                if i < self.ref_line.len() {
                    self.ref_line[i] = columns;
                }
                self.coding_line[0] = 0;
                self.coding_pos = 0;
                let mut ref_pos = 0usize;
                let mut black_pixels = 0usize;
                while self.coding_pos < self.coding_line.len()
                    && self.coding_line[self.coding_pos] < columns
                {
                    let code1 = self.get_two_dim_code();
                    match code1 {
                        PASS => {
                            let target = self.ref_at(ref_pos + 1);
                            self.add_pixels(target, black_pixels);
                            if target < columns {
                                ref_pos += 2;
                            }
                        }
                        HORIZ => {
                            let (mut run1, mut run2);
                            if black_pixels != 0 {
                                run1 = 0;
                                loop {
                                    let code = self.get_black_code();
                                    run1 += code;
                                    if code < 64 {
                                        break;
                                    }
                                }
                                run2 = 0;
                                loop {
                                    let code = self.get_white_code();
                                    run2 += code;
                                    if code < 64 {
                                        break;
                                    }
                                }
                            } else {
                                run1 = 0;
                                loop {
                                    let code = self.get_white_code();
                                    run1 += code;
                                    if code < 64 {
                                        break;
                                    }
                                }
                                run2 = 0;
                                loop {
                                    let code = self.get_black_code();
                                    run2 += code;
                                    if code < 64 {
                                        break;
                                    }
                                }
                            }
                            let base = self.coding_line[self.coding_pos] as i64;
                            self.add_pixels((base + i64::from(run1)).max(0) as usize, black_pixels);
                            if self.coding_line[self.coding_pos] < columns {
                                let base = self.coding_line[self.coding_pos] as i64;
                                self.add_pixels(
                                    (base + i64::from(run2)).max(0) as usize,
                                    black_pixels ^ 1,
                                );
                            }
                            self.scan_ref(&mut ref_pos);
                        }
                        VERT_R3 => {
                            let target = self.ref_at(ref_pos) + 3;
                            self.add_pixels(target, black_pixels);
                            black_pixels ^= 1;
                            self.step_ref(&mut ref_pos);
                        }
                        VERT_R2 => {
                            let target = self.ref_at(ref_pos) + 2;
                            self.add_pixels(target, black_pixels);
                            black_pixels ^= 1;
                            self.step_ref(&mut ref_pos);
                        }
                        VERT_R1 => {
                            let target = self.ref_at(ref_pos) + 1;
                            self.add_pixels(target, black_pixels);
                            black_pixels ^= 1;
                            self.step_ref(&mut ref_pos);
                        }
                        VERT0 => {
                            let target = self.ref_at(ref_pos);
                            self.add_pixels(target, black_pixels);
                            black_pixels ^= 1;
                            self.step_ref(&mut ref_pos);
                        }
                        VERT_L3 => {
                            let target = self.ref_at(ref_pos) as i64 - 3;
                            self.add_pixels_neg(target, black_pixels);
                            black_pixels ^= 1;
                            self.step_ref_back(&mut ref_pos);
                        }
                        VERT_L2 => {
                            let target = self.ref_at(ref_pos) as i64 - 2;
                            self.add_pixels_neg(target, black_pixels);
                            black_pixels ^= 1;
                            self.step_ref_back(&mut ref_pos);
                        }
                        VERT_L1 => {
                            let target = self.ref_at(ref_pos) as i64 - 1;
                            self.add_pixels_neg(target, black_pixels);
                            black_pixels ^= 1;
                            self.step_ref_back(&mut ref_pos);
                        }
                        _ => {
                            // ccittEOF or an unknown code: finish the row.
                            self.add_pixels(columns, 0);
                            self.eof = code1 == EOF;
                            self.err = code1 != EOF;
                        }
                    }
                }
            } else {
                self.coding_line[0] = 0;
                self.coding_pos = 0;
                let mut black_pixels = 0usize;
                while self.coding_pos < self.coding_line.len()
                    && self.coding_line[self.coding_pos] < columns
                {
                    let mut run = 0i32;
                    if black_pixels != 0 {
                        loop {
                            let code = self.get_black_code();
                            run += code;
                            if code < 64 {
                                break;
                            }
                        }
                    } else {
                        loop {
                            let code = self.get_white_code();
                            run += code;
                            if code < 64 {
                                break;
                            }
                        }
                    }
                    let base = self.coding_line[self.coding_pos] as i64;
                    self.add_pixels((base + i64::from(run)).max(0) as usize, black_pixels);
                    black_pixels ^= 1;
                }
            }
            let mut got_eol = false;
            if self.byte_align {
                self.input_bits &= !7;
            }
            if !self.eoblock && self.row + 1 == self.rows {
                self.rows_done = true;
            } else {
                let mut code1 = self.look_bits(12);
                if self.eoline {
                    while code1 != EOF && code1 != 1 {
                        self.eat_bits(1);
                        code1 = self.look_bits(12);
                    }
                } else {
                    while code1 == 0 {
                        self.eat_bits(1);
                        code1 = self.look_bits(12);
                    }
                }
                if code1 == 1 {
                    self.eat_bits(12);
                    got_eol = true;
                } else if code1 == EOF {
                    self.eof = true;
                }
            }
            if !self.eof && self.encoding > 0 && !self.rows_done {
                self.next_line_2d = self.look_bits(1) == 0;
                self.eat_bits(1);
            }
            if self.eoblock && got_eol && self.byte_align {
                if self.look_bits(12) == 1 {
                    self.eat_bits(12);
                    if self.encoding > 0 {
                        self.look_bits(1);
                        self.eat_bits(1);
                    }
                    if self.encoding >= 0 {
                        for _ in 0..4 {
                            self.look_bits(12);
                            self.eat_bits(12);
                            if self.encoding > 0 {
                                self.look_bits(1);
                                self.eat_bits(1);
                            }
                        }
                    }
                    self.eof = true;
                }
            } else if self.err && self.eoline {
                loop {
                    let code1 = self.look_bits(13);
                    if code1 == EOF {
                        self.eof = true;
                        return None;
                    }
                    if code1 >> 1 == 1 {
                        break;
                    }
                    self.eat_bits(1);
                }
                self.eat_bits(12);
                if self.encoding > 0 {
                    self.eat_bits(1);
                    self.next_line_2d = false;
                }
            }
            self.output_bits = if self.coding_line[0] > 0 {
                self.coding_pos = 0;
                self.coding_line[0]
            } else {
                self.coding_pos = 1;
                self.coding_line[1]
            };
            self.row += 1;
        }

        // Emit one byte out of the current run of same-coloured pixels.
        let byte;
        if self.output_bits >= 8 {
            byte = if self.coding_pos & 1 != 0 { 0u8 } else { 0xff };
            self.output_bits -= 8;
            if self.output_bits == 0 && self.coding_line[self.coding_pos] < columns {
                self.coding_pos += 1;
                self.output_bits =
                    self.coding_line[self.coding_pos] - self.coding_line[self.coding_pos - 1];
            }
        } else {
            let mut bits_left = 8i32;
            let mut value = 0u32;
            loop {
                if self.output_bits as i32 > bits_left {
                    value <<= bits_left;
                    if self.coding_pos & 1 == 0 {
                        value |= 0xFFu32 >> (8 - bits_left);
                    }
                    self.output_bits -= bits_left as usize;
                    bits_left = 0;
                } else {
                    let take = self.output_bits as i32;
                    value <<= take;
                    if self.coding_pos & 1 == 0 {
                        value |= 0xFFu32 >> (8 - take);
                    }
                    bits_left -= take;
                    self.output_bits = 0;
                    if self.coding_line[self.coding_pos] < columns {
                        self.coding_pos += 1;
                        self.output_bits = self.coding_line[self.coding_pos]
                            - self.coding_line[self.coding_pos - 1];
                    } else if bits_left > 0 {
                        value <<= bits_left;
                        bits_left = 0;
                    }
                }
                if bits_left == 0 {
                    break;
                }
            }
            byte = value as u8;
        }
        Some(if self.black { byte ^ 0xFF } else { byte })
    }

    /// After a vertical code: advance the reference cursor past transitions
    /// the new coding position has passed (the `++refPos` + scan of pdf.js).
    fn step_ref(&mut self, ref_pos: &mut usize) {
        if self.coding_line[self.coding_pos] < self.columns {
            *ref_pos += 1;
            self.scan_ref(ref_pos);
        }
    }

    fn step_ref_back(&mut self, ref_pos: &mut usize) {
        if self.coding_line[self.coding_pos] < self.columns {
            if *ref_pos > 0 {
                *ref_pos -= 1;
            } else {
                *ref_pos += 1;
            }
            self.scan_ref(ref_pos);
        }
    }

    fn scan_ref(&self, ref_pos: &mut usize) {
        while *ref_pos < self.ref_line.len() {
            let at = self.ref_line[*ref_pos];
            if at > self.coding_line[self.coding_pos] || at >= self.columns {
                break;
            }
            *ref_pos += 2;
        }
    }

    /// A reference-line transition, with the end-of-line value past the end —
    /// the `undefined` a JavaScript out-of-range read would give, made safe.
    fn ref_at(&self, index: usize) -> usize {
        self.ref_line.get(index).copied().unwrap_or(self.columns)
    }

    fn add_pixels(&mut self, a1: usize, black_pixels: usize) {
        let columns = self.columns;
        let mut coding_pos = self.coding_pos;
        if a1 > self.coding_line[coding_pos] {
            let mut a1 = a1;
            if a1 > columns {
                self.err = true;
                a1 = columns;
            }
            if (coding_pos & 1) ^ black_pixels != 0 {
                coding_pos += 1;
            }
            if coding_pos < self.coding_line.len() {
                self.coding_line[coding_pos] = a1;
            }
        }
        self.coding_pos = coding_pos;
    }

    fn add_pixels_neg(&mut self, a1: i64, black_pixels: usize) {
        let columns = self.columns;
        let mut coding_pos = self.coding_pos;
        if a1 > self.coding_line[coding_pos] as i64 {
            let mut a1 = a1;
            if a1 > columns as i64 {
                self.err = true;
                a1 = columns as i64;
            }
            if (coding_pos & 1) ^ black_pixels != 0 {
                coding_pos += 1;
            }
            if coding_pos < self.coding_line.len() {
                self.coding_line[coding_pos] = a1 as usize;
            }
        } else if a1 < self.coding_line[coding_pos] as i64 {
            let mut a1 = a1;
            if a1 < 0 {
                self.err = true;
                a1 = 0;
            }
            while coding_pos > 0 && a1 < self.coding_line[coding_pos - 1] as i64 {
                coding_pos -= 1;
            }
            if coding_pos < self.coding_line.len() {
                self.coding_line[coding_pos] = a1 as usize;
            }
        }
        self.coding_pos = coding_pos;
    }

    fn find_table_code(
        &mut self,
        start: u32,
        end: u32,
        table: &[[i32; 2]],
        limit: usize,
    ) -> (bool, i32, bool) {
        for width in start..=end {
            let mut code = self.look_bits(width);
            if code == EOF {
                return (true, 1, false);
            }
            if width < end {
                code <<= end - width;
            }
            if limit == 0 || code >= limit as i32 {
                let index = (code - limit as i32) as usize;
                if let Some(entry) = table.get(index) {
                    if entry[0] as u32 == width {
                        self.eat_bits(width);
                        return (true, entry[1], true);
                    }
                }
            }
        }
        (false, 0, false)
    }

    fn get_two_dim_code(&mut self) -> i32 {
        if self.eoblock {
            let code = self.look_bits(7);
            if code >= 0 {
                if let Some(entry) = TWO_DIM_TABLE.get(code as usize) {
                    if entry[0] > 0 {
                        self.eat_bits(entry[0] as u32);
                        return entry[1];
                    }
                }
            }
        } else {
            let (found, value, exact) = self.find_table_code(1, 7, &TWO_DIM_TABLE, 0);
            if found && exact {
                return value;
            }
        }
        EOF
    }

    fn get_white_code(&mut self) -> i32 {
        if self.eoblock {
            let code = self.look_bits(12);
            if code == EOF {
                return 1;
            }
            let entry = if code >> 5 == 0 {
                WHITE_TABLE_1.get(code as usize)
            } else {
                WHITE_TABLE_2.get((code >> 3) as usize)
            };
            if let Some(entry) = entry {
                if entry[0] > 0 {
                    self.eat_bits(entry[0] as u32);
                    return entry[1];
                }
            }
        } else {
            let (found, value, _) = self.find_table_code(1, 9, &WHITE_TABLE_2, 0);
            if found {
                return value;
            }
            let (found, value, _) = self.find_table_code(11, 12, &WHITE_TABLE_1, 0);
            if found {
                return value;
            }
        }
        self.eat_bits(1);
        1
    }

    fn get_black_code(&mut self) -> i32 {
        if self.eoblock {
            let code = self.look_bits(13);
            if code == EOF {
                return 1;
            }
            let entry = if code >> 7 == 0 {
                BLACK_TABLE_1.get(code as usize)
            } else if code >> 9 == 0 {
                BLACK_TABLE_2.get(((code >> 1) - 64) as usize)
            } else {
                BLACK_TABLE_3.get((code >> 7) as usize)
            };
            if let Some(entry) = entry {
                if entry[0] > 0 {
                    self.eat_bits(entry[0] as u32);
                    return entry[1];
                }
            }
        } else {
            let (found, value, _) = self.find_table_code(2, 6, &BLACK_TABLE_3, 0);
            if found {
                return value;
            }
            let (found, value, _) = self.find_table_code(7, 12, &BLACK_TABLE_2, 64);
            if found {
                return value;
            }
            let (found, value, _) = self.find_table_code(10, 13, &BLACK_TABLE_1, 0);
            if found {
                return value;
            }
        }
        self.eat_bits(1);
        1
    }

    fn look_bits(&mut self, n: u32) -> i32 {
        let mask = 0xFFFFu32 >> (16 - n);
        while self.input_bits < n {
            let byte = if self.pos < self.source.len() {
                let value = i32::from(self.source[self.pos]);
                self.pos += 1;
                value
            } else {
                -1
            };
            if byte == -1 {
                if self.input_bits == 0 {
                    return EOF;
                }
                return ((self.input_buf << (n - self.input_bits)) & mask) as i32;
            }
            self.input_buf = (self.input_buf << 8) | u32::from(byte as u8);
            self.input_bits += 8;
        }
        ((self.input_buf >> (self.input_bits - n)) & mask) as i32
    }

    fn eat_bits(&mut self, n: u32) {
        if self.input_bits >= n {
            self.input_bits -= n;
        } else {
            self.input_bits = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g4(data: &[u8], columns: usize, rows: usize, black_is1: bool) -> Option<Vec<u8>> {
        decode(
            data,
            &Params {
                k: -1,
                columns,
                rows,
                black_is1,
                ..Params::default()
            },
        )
    }

    #[test]
    fn white_rows_decode_to_white() {
        // Four group-4 rows, each a single V0 against the white reference line.
        let bytes = g4(&[0b1111_0000], 8, 4, false).unwrap();
        assert_eq!(bytes, vec![0xFF; 4]);
    }

    /// `EndOfBlock = false` with `Rows` set: the decoder stops after the
    /// named row count instead of scanning for end-of-block markers.
    fn g4_rows(data: &[u8], columns: usize, rows: usize, black_is1: bool) -> Option<Vec<u8>> {
        decode(
            data,
            &Params {
                k: -1,
                columns,
                rows,
                black_is1,
                end_of_block: false,
                ..Params::default()
            },
        )
    }

    #[test]
    fn a_black_row_comes_out_black() {
        // Horizontal mode: white run 0, black run 8.
        let bytes = g4_rows(&[0b0010_0110, 0b1010_0001, 0b0100_0000], 8, 1, false).unwrap();
        assert_eq!(bytes, vec![0x00]);
        // BlackIs1 flips every sample.
        let bytes = g4_rows(&[0b0010_0110, 0b1010_0001, 0b0100_0000], 8, 1, true).unwrap();
        assert_eq!(bytes, vec![0xFF]);
    }

    #[test]
    fn half_white_half_black() {
        // Horizontal mode over 16 columns: white run 8, black run 8.
        let bytes = g4_rows(&[0b0011_0011, 0b0001_0100], 16, 1, false).unwrap();
        assert_eq!(bytes, vec![0xFF, 0x00]);
    }

    #[test]
    fn empty_stream_yields_the_white_byte_pdfjs_would() {
        // pdf.js decodes an empty stream to a single white byte; matching it
        // keeps a blank scan blank instead of failing the page.
        assert_eq!(g4(&[], 8, 1, false).unwrap(), vec![0xFF]);
    }
}
