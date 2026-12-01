//! Source Map v3 output (DESIGN.md §4.10).

/// One generated position and the source position it came from, all 0-based. Columns count
/// UTF-16 code units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Mapping {
    pub(crate) gen_line: u32,
    pub(crate) gen_col: u32,
    pub(crate) src_line: u32,
    pub(crate) src_col: u32,
}

/// The mappings from one generated Luau file back to its one source file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceMap {
    mappings: Vec<Mapping>,
}

impl SourceMap {
    pub(crate) fn new(mut mappings: Vec<Mapping>) -> Self {
        mappings.sort_by_key(|m| (m.gen_line, m.gen_col));
        Self { mappings }
    }

    /// The number of mappings.
    pub fn len(&self) -> usize {
        self.mappings.len()
    }

    /// Whether there are no mappings.
    pub fn is_empty(&self) -> bool {
        self.mappings.is_empty()
    }

    /// The source position that the generated `(line, col)` comes from: the nearest mapping at
    /// or before it on the same line. Lines and columns are 0-based.
    pub fn lookup(&self, line: u32, col: u32) -> Option<(u32, u32)> {
        self.mappings
            .iter()
            .rfind(|m| m.gen_line == line && m.gen_col <= col)
            .map(|m| (m.src_line, m.src_col))
    }

    /// Writes the map as Source Map v3 JSON. `file` is the generated file's name and `source`
    /// the path of the source, relative to the map.
    pub fn to_json(&self, file: &str, source: &str) -> String {
        let json = serde_json::json!({
            "version": 3,
            "file": file,
            "sources": [source],
            "names": [],
            "mappings": self.encode(),
        });
        let mut text = json.to_string();
        text.push('\n');
        text
    }

    /// The `mappings` field: `;` between generated lines, `,` between segments, each segment
    /// the Base64 VLQ deltas of generated column, source index, source line and source column.
    fn encode(&self) -> String {
        let mut out = String::new();
        let mut line = 0;
        let mut prev_gen_col = 0i64;
        let mut prev_src_line = 0i64;
        let mut prev_src_col = 0i64;
        let mut first_on_line = true;
        for m in &self.mappings {
            while line < m.gen_line {
                out.push(';');
                line += 1;
                prev_gen_col = 0;
                first_on_line = true;
            }
            if !first_on_line {
                out.push(',');
            }
            first_on_line = false;
            let (gen_col, src_line, src_col) = (
                i64::from(m.gen_col),
                i64::from(m.src_line),
                i64::from(m.src_col),
            );
            vlq(&mut out, gen_col - prev_gen_col);
            vlq(&mut out, 0);
            vlq(&mut out, src_line - prev_src_line);
            vlq(&mut out, src_col - prev_src_col);
            prev_gen_col = gen_col;
            prev_src_line = src_line;
            prev_src_col = src_col;
        }
        out
    }
}

/// Appends `value` as Base64 VLQ.
fn vlq(out: &mut String, value: i64) {
    const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut rest = if value < 0 {
        (value.unsigned_abs() << 1) | 1
    } else {
        value.unsigned_abs() << 1
    };
    loop {
        // The mask keeps the digit below 32.
        let mut digit = (rest & 0b1_1111) as usize;
        rest >>= 5;
        if rest > 0 {
            digit |= 0b10_0000;
        }
        out.push(char::from(BASE64[digit]));
        if rest == 0 {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vlq_matches_the_spec_examples() {
        let encode = |v| {
            let mut s = String::new();
            vlq(&mut s, v);
            s
        };
        assert_eq!(encode(0), "A");
        assert_eq!(encode(1), "C");
        assert_eq!(encode(-1), "D");
        assert_eq!(encode(15), "e");
        assert_eq!(encode(16), "gB");
        assert_eq!(encode(-17), "jB");
    }

    #[test]
    fn mappings_use_deltas_and_line_separators() {
        let map = SourceMap::new(vec![
            Mapping {
                gen_line: 2,
                gen_col: 0,
                src_line: 0,
                src_col: 0,
            },
            Mapping {
                gen_line: 2,
                gen_col: 6,
                src_line: 0,
                src_col: 4,
            },
            Mapping {
                gen_line: 3,
                gen_col: 1,
                src_line: 1,
                src_col: 4,
            },
        ]);
        assert_eq!(map.encode(), ";;AAAA,MAAI;CACA");
        assert_eq!(map.lookup(2, 8), Some((0, 4)));
        assert_eq!(map.lookup(1, 0), None);
        let json = map.to_json("a.luau", "../src/a.mc");
        assert_eq!(
            json,
            "{\"file\":\"a.luau\",\"mappings\":\";;AAAA,MAAI;CACA\",\"names\":[],\
             \"sources\":[\"../src/a.mc\"],\"version\":3}\n"
        );
    }
}
