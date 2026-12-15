//! Flat travel prints for the preview and the offline thumbnail sources.
//! Keep each silhouette distinct even in a folded 32 px strip.
use crate::pixels::Image;

const SIDE: i32 = 192;
const PAPER: u32 = 0xfff7da;
const INK: u32 = 0x17395a;
const RED: u32 = 0xef4b32;

pub(crate) fn postcard(name: &str) -> Image {
    let mut p = Print(vec![0; (SIDE * SIDE) as usize]);
    match name {
        "海岸.png" => {
            p.band(0, 0x76cbe2);
            p.band(60, 0x287db1);
            p.cut(PAPER, &[(30, 27), (46, 27), (52, 70), (24, 70)]);
            p.cut(RED, &[(28, 41), (48, 41), (50, 53), (26, 53)]);
            p.cut(INK, &[(29, 18), (47, 18), (47, 30), (29, 30)]);
            p.cut(0xffcd57, &[(34, 20), (42, 20), (42, 27), (34, 27)]);
            p.cut(RED, &[(24, 19), (38, 8), (52, 19)]);
            p.cut(PAPER, &[(58, 70), (96, 68), (96, 73)]);
            p.cut(
                INK,
                &[(0, 57), (56, 65), (75, 83), (96, 88), (96, 96), (0, 96)],
            );
        }
        "峡谷.png" => {
            p.band(0, 0xffc978);
            p.disk(59, 28, 16, PAPER);
            p.band(52, 0xe8793b);
            p.cut(0xcf4932, &[(0, 21), (30, 21), (34, 48), (75, 82), (0, 92)]);
            p.cut(
                0x8b3342,
                &[(96, 38), (74, 38), (71, 58), (20, 96), (96, 96)],
            );
            p.cut(0x4a2846, &[(0, 41), (17, 41), (21, 67), (78, 96), (0, 96)]);
        }
        "山林.png" => {
            p.band(0, 0xb5ead4);
            p.cut(0x58b59b, &[(0, 55), (96, 27), (96, 96), (0, 96)]);
            p.band(77, 0x207c70);
            for (x, y, color) in [(19, 28, 0x207c70), (77, 39, 0x12595a), (45, 8, 0x093e41)] {
                let tier = y + (96 - y) / 2;
                p.cut(color, &[(x - 17, tier), (x, y), (x + 17, tier)]);
                p.cut(color, &[(x - 25, 96), (x, y + (96 - y) / 5), (x + 25, 96)]);
            }
        }
        "落日.png" => {
            p.band(0, 0xff785e);
            p.band(40, 0xffab59);
            p.disk(48, 48, 31, 0xfff1a1);
            p.band(59, 0xb44058);
            p.cut(0xffcf68, &[(16, 62), (79, 62), (48, 70)]);
            p.cut(0xff9362, &[(29, 73), (65, 73), (42, 79)]);
            p.cut(0x652149, &[(0, 66), (96, 95), (0, 96)]);
        }
        "海湾.png" => {
            p.band(0, 0x8fdcf3);
            p.disk(27, 43, 23, 0x215769);
            p.disk(27, 43, 11, 0x8fdcf3);
            p.band(43, 0x1173a1);
            p.band(59, 0x16b9ba);
            p.cut(0x215769, &[(0, 32), (16, 36), (16, 52), (0, 55)]);
            p.cut(0x215769, &[(38, 38), (49, 38), (55, 51), (38, 51)]);
            p.cut(PAPER, &[(0, 91), (71, 66), (96, 47), (96, 96), (0, 96)]);
            p.cut(0xffcb74, &[(9, 96), (78, 70), (96, 55), (96, 96)]);
        }
        "绿洲.png" => {
            p.band(0, 0xffdc89);
            p.cut(0xf29740, &[(0, 74), (96, 42), (96, 96), (0, 96)]);
            p.band(71, 0x36b9aa);
            p.cut(0x0b5250, &[(16, 91), (35, 29), (39, 29), (26, 91)]);
            p.cut(
                0x0b5250,
                &[(8, 21), (26, 17), (38, 26), (47, 10), (65, 9), (46, 29)],
            );
            p.cut(0x0b5250, &[(4, 47), (16, 29), (55, 26), (74, 43), (36, 35)]);
            p.cut(0x0b5250, &[(0, 71), (67, 96), (0, 96)]);
        }
        "远山.png" => {
            p.band(0, 0x72b6ed);
            p.cut(
                0x4677c9,
                &[(0, 69), (24, 34), (78, 79), (96, 58), (96, 96), (0, 96)],
            );
            p.cut(0x2f519d, &[(0, 96), (56, 12), (96, 75), (96, 96)]);
            p.cut(0x1d3668, &[(56, 12), (96, 75), (96, 96), (41, 96)]);
            p.cut(
                PAPER,
                &[(30, 51), (56, 12), (79, 49), (59, 40), (49, 57), (45, 44)],
            );
            p.cut(INK, &[(0, 77), (96, 96), (0, 96)]);
        }
        "暮色.png" => {
            p.band(0, 0x433d85);
            p.disk(36, 30, 20, PAPER);
            p.disk(46, 22, 17, 0x433d85);
            p.band(57, 0xae7ab1);
            p.band(68, 0xffa49a);
            p.band(74, 0x7568b9);
            p.cut(
                0x292657,
                &[(96, 35), (71, 45), (65, 65), (18, 85), (96, 85)],
            );
            p.cut(0x1e1b45, &[(0, 57), (30, 68), (38, 83), (85, 96), (0, 96)]);
        }
        "海风.png" => {
            p.band(0, 0x32b5c8);
            p.band(65, 0x1d69a0);
            p.cut(PAPER, &[(16, 61), (54, 8), (54, 61)]);
            p.cut(0xffcc51, &[(59, 23), (82, 61), (59, 61)]);
            p.cut(RED, &[(10, 65), (88, 65), (74, 77), (22, 77)]);
            p.cut(INK, &[(0, 95), (96, 73), (96, 96)]);
        }
        _ => unreachable!("unknown sample print: {name}"),
    }
    Image {
        w: SIDE,
        h: SIDE,
        data: p.0,
    }
}

// Draw back to front in 96-unit squares at two pixels per unit.
struct Print(Vec<u32>);
impl Print {
    fn band(&mut self, y: i32, rgb: u32) {
        self.0[(2 * y * SIDE) as usize..].fill(0xff000000 | rgb);
    }

    fn disk(&mut self, x: i32, y: i32, radius: i32, rgb: u32) {
        for dy in -2 * radius..2 * radius {
            let half = (4 * radius * radius - dy * dy).isqrt();
            let mid = (2 * y + dy) * SIDE + 2 * x;
            self.0[(mid - half) as usize..(mid + half) as usize].fill(0xff000000 | rgb);
        }
    }

    fn cut(&mut self, rgb: u32, points: &[(i32, i32)]) {
        let mut edges = Vec::with_capacity(points.len());
        for y in 0..SIDE {
            let mut prev = points[points.len() - 1];
            for &(x1, y1) in points {
                let (x0, y0) = prev;
                if (y >= 2 * y0) != (y >= 2 * y1) {
                    let x = 2 * x0 + (y - 2 * y0) * (x1 - x0) / (y1 - y0);
                    edges.push(x.clamp(0, SIDE));
                }
                prev = (x1, y1);
            }
            edges.sort_unstable();
            let start = y * SIDE;
            for pair in edges.chunks_exact(2) {
                self.0[(start + pair[0]) as usize..(start + pair[1]) as usize]
                    .fill(0xff000000 | rgb);
            }
            edges.clear();
        }
    }
}
