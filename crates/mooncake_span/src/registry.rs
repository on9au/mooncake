//! The registry of diagnostic codes and their explanations (DESIGN.md §13.5).

use crate::Code;

/// A diagnostic code with its long-form explanation.
///
/// Each phase crate declares its codes with [`diagnostic_codes!`](crate::diagnostic_codes), which
/// builds these from Markdown files, so every code has an explanation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CodeDoc {
    code: Code,
    explanation: &'static str,
}

impl CodeDoc {
    /// Pairs a code with its explanation. Use [`diagnostic_codes!`](crate::diagnostic_codes)
    /// rather than calling this directly.
    pub const fn new(code: Code, explanation: &'static str) -> Self {
        Self { code, explanation }
    }

    /// Returns the code.
    pub const fn code(&self) -> Code {
        self.code
    }

    /// Returns the explanation as Markdown. Its first line is a `# Title` heading.
    pub const fn explanation(&self) -> &'static str {
        self.explanation
    }

    /// Returns the explanation's title: its first line without the leading `# `, or an empty
    /// string if the first line isn't a heading.
    pub fn title(&self) -> &'static str {
        self.explanation
            .lines()
            .next()
            .and_then(|line| line.strip_prefix("# "))
            .unwrap_or("")
    }
}

/// Declares a crate's diagnostic codes and its `CODES` registry.
///
/// Each entry is `CODE NAME`. It defines `pub(crate) const NAME: Code` and adds the code to
/// `pub const CODES: &[CodeDoc]`, with the explanation read from `codes/CODE.md` in the crate's
/// directory. A code without that file doesn't compile.
///
/// ```ignore
/// mooncake_span::diagnostic_codes! {
///     E0006 INVALID_NUMBER,
///     W0101 REDUNDANT_PARENS,
/// }
/// ```
#[macro_export]
macro_rules! diagnostic_codes {
    ($($code:ident $name:ident),* $(,)?) => {
        $(
            pub(crate) const $name: $crate::Code = $crate::Code::new(stringify!($code));
        )*

        /// Every diagnostic code this crate reports, with its explanation.
        pub const CODES: &[$crate::CodeDoc] = &[
            $(
                $crate::CodeDoc::new(
                    $name,
                    include_str!(concat!(
                        env!("CARGO_MANIFEST_DIR"),
                        "/codes/",
                        stringify!($code),
                        ".md"
                    )),
                ),
            )*
        ];
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_is_the_first_heading() {
        let doc = CodeDoc::new(Code::new("E0001"), "# Unexpected character\n\nBody.\n");
        assert_eq!(doc.title(), "Unexpected character");
        let untitled = CodeDoc::new(Code::new("E0002"), "No heading.\n");
        assert_eq!(untitled.title(), "");
    }
}
