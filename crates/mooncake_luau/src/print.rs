//! Writes the Luau syntax tree as text, tab-indented, recording where each node came from.

use mooncake_span::{SourceDb, Span};

use crate::ast::{Expr, ExprKind, Function, InterpPart, Stmt, StmtKind, Type, UnOp};
use crate::source_map::Mapping;

/// The width, with tabs counted as four columns, past which a long `if`-expression is split
/// across lines.
const MAX_WIDTH: u32 = 100;

/// Prints statements and collects their source mappings.
pub(crate) struct Printer<'db> {
    db: &'db SourceDb,
    out: String,
    /// The 0-based line and UTF-16 column the next character goes to.
    line: u32,
    col: u32,
    indent: usize,
    mappings: Vec<Mapping>,
    /// With `--line-comments`, the source file's name for the `-- foo.mc:12` comments.
    comment_name: Option<String>,
    /// The 1-based source line of the statement that starts the current output line.
    line_source: Option<u32>,
    /// Whether the statement being printed ends with `;`, because the next one starts with `(`
    /// and would otherwise read as a call of its last expression.
    separate: bool,
    /// Inside an interpolated string, where expressions stay on one line.
    in_interp: bool,
}

impl<'db> Printer<'db> {
    pub(crate) fn new(db: &'db SourceDb, comment_name: Option<String>) -> Self {
        Self {
            db,
            out: String::new(),
            line: 0,
            col: 0,
            indent: 0,
            mappings: Vec::new(),
            comment_name,
            line_source: None,
            separate: false,
            in_interp: false,
        }
    }

    pub(crate) fn finish(self) -> (String, Vec<Mapping>) {
        (self.out, self.mappings)
    }

    /// Writes text that contains no line break.
    fn write(&mut self, text: &str) {
        self.out.push_str(text);
        let units: usize = text.chars().map(char::len_utf16).sum();
        self.col += u32::try_from(units).expect("a line is shorter than 2^32 units");
    }

    pub(crate) fn newline(&mut self) {
        if let (Some(name), Some(line)) = (&self.comment_name, self.line_source.take()) {
            let comment = format!(" -- {name}:{line}");
            self.write(&comment);
        }
        self.out.push('\n');
        self.line += 1;
        self.col = 0;
    }

    pub(crate) fn line(&mut self, text: &str) {
        self.write(text);
        self.newline();
    }

    fn start_line(&mut self) {
        for _ in 0..self.indent {
            self.write("\t");
        }
    }

    /// Records that the next character comes from `span`.
    fn mark(&mut self, span: Option<Span>) {
        let Some(span) = span else {
            return;
        };
        let source = self.db.line_col(span.file(), span.start());
        let mapping = Mapping {
            gen_line: self.line,
            gen_col: self.col,
            src_line: source.line,
            src_col: source.col,
        };
        if self
            .mappings
            .last()
            .is_none_or(|last| (last.gen_line, last.gen_col) != (mapping.gen_line, mapping.gen_col))
        {
            self.mappings.push(mapping);
        }
    }

    // ---- statements -----------------------------------------------------------------------

    /// Prints a file's top-level statements, with blank lines around functions.
    pub(crate) fn chunk(&mut self, stmts: &[Stmt]) {
        let mut prev: Option<&Stmt> = None;
        for (index, stmt) in stmts.iter().enumerate() {
            if let Some(prev) = prev {
                let forward = |s: &Stmt| {
                    matches!(
                        &s.kind,
                        StmtKind::Local {
                            ty: Some(Type::Function { .. }),
                            value: None,
                            ..
                        }
                    )
                };
                let function = |s: &Stmt| {
                    matches!(
                        s.kind,
                        StmtKind::LocalFunction(_)
                            | StmtKind::Function(_)
                            | StmtKind::TypeAlias { .. }
                    )
                };
                if function(stmt)
                    || function(prev)
                    || (forward(prev) && !forward(stmt))
                    || matches!(stmt.kind, StmtKind::Return(_))
                {
                    self.newline();
                }
            }
            self.stmt_before(stmt, stmts.get(index + 1));
            prev = Some(stmt);
        }
    }

    fn block(&mut self, stmts: &[Stmt]) {
        self.indent += 1;
        for (index, stmt) in stmts.iter().enumerate() {
            self.stmt_before(stmt, stmts.get(index + 1));
        }
        self.indent -= 1;
    }

    fn stmt(&mut self, stmt: &Stmt) {
        self.start_line();
        self.mark(stmt.span);
        if self.comment_name.is_some()
            && let Some(span) = stmt.span
        {
            self.line_source = Some(self.db.line_col(span.file(), span.start()).line + 1);
        }
        match &stmt.kind {
            StmtKind::Local { name, ty, value } => {
                self.write("local ");
                self.write(name);
                if let Some(ty) = ty {
                    self.write(": ");
                    self.ty(ty);
                }
                if let Some(value) = value {
                    self.write(" = ");
                    self.expr(value, 0);
                }
            }
            StmtKind::LocalFunction(function) => {
                self.write("local ");
                self.function(function);
                return;
            }
            StmtKind::Function(function) => {
                self.function(function);
                return;
            }
            StmtKind::Assign { target, value } => {
                self.expr(target, 0);
                self.write(" = ");
                self.expr(value, 0);
            }
            StmtKind::CompoundAssign { op, target, value } => {
                self.expr(target, 0);
                self.write(" ");
                self.write(op.as_str());
                self.write("= ");
                self.expr(value, 0);
            }
            StmtKind::Call(call) => self.prefix_expr(call),
            StmtKind::If {
                branches,
                else_body,
            } => {
                for (index, (cond, body)) in branches.iter().enumerate() {
                    if index > 0 {
                        self.start_line();
                        self.write("else");
                    }
                    self.write("if ");
                    self.expr(cond, 0);
                    self.write(" then");
                    self.newline();
                    self.block(body);
                }
                if let Some(body) = else_body {
                    self.start_line();
                    self.write("else");
                    self.newline();
                    self.block(body);
                }
                self.start_line();
                self.write("end");
            }
            StmtKind::While { cond, body } => {
                self.write("while ");
                self.expr(cond, 0);
                self.write(" do");
                self.newline();
                self.block(body);
                self.start_line();
                self.write("end");
            }
            StmtKind::NumericFor {
                var,
                start,
                end,
                body,
            } => {
                self.write("for ");
                self.write(var);
                self.write(" = ");
                self.expr(start, 0);
                self.write(", ");
                self.expr(end, 0);
                self.write(" do");
                self.newline();
                self.block(body);
                self.start_line();
                self.write("end");
            }
            StmtKind::GenericFor {
                vars,
                iterable,
                body,
            } => {
                self.write("for ");
                self.write(&vars.join(", "));
                self.write(" in ");
                self.expr(iterable, 0);
                self.write(" do");
                self.newline();
                self.block(body);
                self.start_line();
                self.write("end");
            }
            StmtKind::TypeAlias { export, name, ty } => {
                if *export {
                    self.write("export ");
                }
                self.write("type ");
                self.write(name);
                self.write(" = ");
                self.ty(ty);
            }
            StmtKind::Do(body) => {
                self.write("do");
                self.newline();
                self.block(body);
                self.start_line();
                self.write("end");
            }
            StmtKind::Return(values) => {
                self.write("return");
                if !values.is_empty() {
                    self.write(" ");
                    self.exprs(values);
                }
            }
            StmtKind::LocalMulti { names, values } => {
                self.write("local ");
                for (index, (name, ty)) in names.iter().enumerate() {
                    if index > 0 {
                        self.write(", ");
                    }
                    self.write(name);
                    if let Some(ty) = ty {
                        self.write(": ");
                        self.ty(ty);
                    }
                }
                if !values.is_empty() {
                    self.write(" = ");
                    self.exprs(values);
                }
            }
            StmtKind::AssignMulti { targets, values } => {
                self.exprs(targets);
                self.write(" = ");
                self.exprs(values);
            }
            StmtKind::Break => self.write("break"),
            StmtKind::Continue => self.write("continue"),
        }
        if std::mem::take(&mut self.separate) {
            self.write(";");
        }
        self.newline();
    }

    /// Prints expressions separated by commas.
    fn exprs(&mut self, exprs: &[Expr]) {
        for (index, expr) in exprs.iter().enumerate() {
            if index > 0 {
                self.write(", ");
            }
            self.expr(expr, 0);
        }
    }

    /// Prints `stmt`, ending it with `;` when `next` starts with `(`.
    fn stmt_before(&mut self, stmt: &Stmt, next: Option<&Stmt>) {
        self.separate = next.is_some_and(starts_with_paren);
        self.stmt(stmt);
        self.separate = false;
    }

    fn function(&mut self, function: &Function) {
        self.write("function ");
        self.write(&function.name);
        self.write("(");
        self.params(&function.params);
        self.write(")");
        if let Some(ret) = &function.ret {
            self.write(": ");
            self.ty(ret);
        }
        self.newline();
        self.block(&function.body);
        self.start_line();
        self.write("end");
        self.newline();
    }

    fn params(&mut self, params: &[(String, Type)]) {
        for (index, (name, ty)) in params.iter().enumerate() {
            if index > 0 {
                self.write(", ");
            }
            if !name.is_empty() {
                self.write(name);
                self.write(": ");
            }
            self.ty(ty);
        }
    }

    /// `function(params): ret`, its body on the following lines, and `end` with nothing after
    /// it, since the expression continues.
    fn function_expr(&mut self, function: &Function) {
        self.write("function(");
        self.params(&function.params);
        self.write(")");
        if let Some(ret) = &function.ret {
            self.write(": ");
            self.ty(ret);
        }
        self.newline();
        self.block(&function.body);
        self.start_line();
        self.write("end");
    }

    // ---- expressions ----------------------------------------------------------------------

    /// Prints an expression, parenthesized if it binds looser than `min_precedence`.
    fn expr(&mut self, expr: &Expr, min_precedence: u8) {
        self.mark(expr.span);
        match &expr.kind {
            ExprKind::Nil => self.write("nil"),
            ExprKind::Bool(value) => self.write(if *value { "true" } else { "false" }),
            ExprKind::Number(text) => self.write(text),
            ExprKind::String(text) => self.write(&quote(text)),
            ExprKind::Interp(parts) => {
                self.write("`");
                for part in parts {
                    match part {
                        InterpPart::Text(text) => self.write(&escape(text, Quote::Backtick)),
                        InterpPart::Expr(value) => {
                            self.write("{");
                            let outer = std::mem::replace(&mut self.in_interp, true);
                            self.expr(value, 0);
                            self.in_interp = outer;
                            self.write("}");
                        }
                    }
                }
                self.write("`");
            }
            ExprKind::Name(_)
            | ExprKind::Field(..)
            | ExprKind::Index(..)
            | ExprKind::Call(..)
            | ExprKind::Paren(_)
            | ExprKind::MethodCall(..) => self.prefix_expr(expr),
            // A whole expression needs no parentheses around its cast: `local x = y :: T`.
            ExprKind::Cast(inner, ty) if min_precedence == 0 => {
                self.prefix_expr(inner);
                self.write(" :: ");
                self.ty(ty);
            }
            ExprKind::Cast(..) => self.prefix_expr(expr),
            ExprKind::Unary(op, operand) => {
                let parens = min_precedence > crate::ast::UNARY_PRECEDENCE;
                if parens {
                    self.write("(");
                }
                self.write(match op {
                    UnOp::Neg => "-",
                    UnOp::Not => "not ",
                    UnOp::Len => "#",
                });
                // `- -x` must not print as the comment `--x`.
                let starts_with_minus = *op == UnOp::Neg
                    && match &operand.kind {
                        ExprKind::Unary(UnOp::Neg, _) => true,
                        ExprKind::Number(text) => text.starts_with('-'),
                        _ => false,
                    };
                if starts_with_minus {
                    self.write("(");
                    self.expr(operand, 0);
                    self.write(")");
                } else {
                    self.expr(operand, crate::ast::UNARY_PRECEDENCE);
                }
                if parens {
                    self.write(")");
                }
            }
            ExprKind::Binary(op, lhs, rhs) => {
                let precedence = op.precedence();
                let parens = precedence < min_precedence;
                if parens {
                    self.write("(");
                }
                self.expr(lhs, precedence);
                self.write(" ");
                self.write(op.as_str());
                self.write(" ");
                self.expr(rhs, precedence + 1);
                if parens {
                    self.write(")");
                }
            }
            ExprKind::IfElse {
                branches,
                else_value,
            } => {
                let parens = min_precedence > 0;
                // A long one with an `elseif` puts each `elseif` and the `else` on its own line, one
                // level in.
                let broken = !self.in_interp && branches.len() > 1 && {
                    let indent = u32::try_from(self.indent).unwrap_or(u32::MAX);
                    let start = self.col.saturating_add(indent.saturating_mul(3));
                    start.saturating_add(self.flat_width(expr)) > MAX_WIDTH
                };
                if parens {
                    self.write("(");
                }
                if broken {
                    self.indent += 1;
                }
                let separate = |printer: &mut Self, keyword: &str| {
                    if broken {
                        printer.newline();
                        printer.start_line();
                        printer.write(keyword);
                    } else {
                        printer.write(" ");
                        printer.write(keyword);
                    }
                };
                for (index, (cond, value)) in branches.iter().enumerate() {
                    if index == 0 {
                        self.write("if ");
                    } else {
                        separate(self, "elseif ");
                    }
                    self.expr(cond, 0);
                    self.write(" then ");
                    self.expr(value, 0);
                }
                separate(self, "else ");
                self.expr(else_value, 0);
                if broken {
                    self.indent -= 1;
                }
                if parens {
                    self.write(")");
                }
            }
            ExprKind::Function(function) => self.function_expr(function),
            ExprKind::Constructor(entries) => {
                if entries.is_empty() {
                    self.write("{}");
                    return;
                }
                self.write("{ ");
                for (index, (key, value)) in entries.iter().enumerate() {
                    if index > 0 {
                        self.write(", ");
                    }
                    self.write(key);
                    self.write(" = ");
                    self.expr(value, 0);
                }
                self.write(" }");
            }
            ExprKind::Table(items) => {
                self.write("{");
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        self.write(", ");
                    }
                    self.expr(item, 0);
                }
                self.write("}");
            }
            ExprKind::Record(entries) => {
                if entries.is_empty() {
                    self.write("{}");
                    return;
                }
                self.write("{");
                self.newline();
                self.indent += 1;
                for (key, value) in entries {
                    self.start_line();
                    if crate::names::is_identifier(key) {
                        self.write(key);
                    } else {
                        self.write("[");
                        self.write(&quote(key));
                        self.write("]");
                    }
                    self.write(" = ");
                    self.expr(value, 0);
                    self.write(",");
                    self.newline();
                }
                self.indent -= 1;
                self.start_line();
                self.write("}");
            }
        }
    }

    /// How many characters `expr` takes on one line.
    fn flat_width(&self, expr: &Expr) -> u32 {
        let mut flat = Printer::new(self.db, None);
        flat.in_interp = true;
        flat.expr(expr, 0);
        u32::try_from(flat.out.chars().count()).unwrap_or(u32::MAX)
    }

    /// Prints an expression where Luau needs a prefix expression: a call's callee, the base of
    /// `.field` or `[index]`, or a call statement.
    fn prefix_expr(&mut self, expr: &Expr) {
        self.mark(expr.span);
        match &expr.kind {
            ExprKind::Name(name) => self.write(name),
            ExprKind::Field(base, field) => {
                self.prefix_expr(base);
                self.write(".");
                self.write(field);
            }
            ExprKind::Index(base, index) => {
                self.prefix_expr(base);
                self.write("[");
                self.expr(index, 0);
                self.write("]");
            }
            ExprKind::Call(callee, args) => {
                self.prefix_expr(callee);
                self.write("(");
                for (index, arg) in args.iter().enumerate() {
                    if index > 0 {
                        self.write(", ");
                    }
                    self.expr(arg, 0);
                }
                self.write(")");
            }
            ExprKind::Paren(inner) => {
                self.write("(");
                self.expr(inner, 0);
                self.write(")");
            }
            ExprKind::Cast(inner, ty) => {
                self.write("(");
                self.expr(inner, 0);
                self.write(" :: ");
                self.ty(ty);
                self.write(")");
            }
            ExprKind::MethodCall(receiver, name, args) => {
                self.prefix_expr(receiver);
                self.write(":");
                self.write(name);
                self.write("(");
                for (index, arg) in args.iter().enumerate() {
                    if index > 0 {
                        self.write(", ");
                    }
                    self.expr(arg, 0);
                }
                self.write(")");
            }
            _ => {
                self.write("(");
                self.expr(expr, 0);
                self.write(")");
            }
        }
    }

    // ---- types ----------------------------------------------------------------------------

    fn ty(&mut self, ty: &Type) {
        match ty {
            Type::Named(name) => self.write(name),
            Type::Optional(inner) => {
                let parens = matches!(
                    **inner,
                    Type::Function { .. } | Type::Intersection(_) | Type::Union(_)
                );
                if parens {
                    self.write("(");
                }
                self.ty(inner);
                if parens {
                    self.write(")");
                }
                self.write("?");
            }
            Type::Array(elem) => {
                self.write("{");
                self.ty(elem);
                self.write("}");
            }
            Type::Map(key, value) => {
                self.write("{[");
                self.ty(key);
                self.write("]: ");
                self.ty(value);
                self.write("}");
            }
            Type::Function { params, ret } => {
                self.write("(");
                self.params(params);
                self.write(") -> ");
                match ret {
                    Some(ret) => self.ty(ret),
                    None => self.write("()"),
                }
            }
            Type::Ref(name) => self.write(name),
            Type::Generic(name, args) => {
                self.write(name);
                self.write("<");
                for (index, arg) in args.iter().enumerate() {
                    if index > 0 {
                        self.write(", ");
                    }
                    self.ty(arg);
                }
                self.write(">");
            }
            Type::Singleton(text) => self.write(&quote(text)),
            Type::Union(parts) => {
                for (index, part) in parts.iter().enumerate() {
                    if index > 0 {
                        self.write(" | ");
                    }
                    self.ty(part);
                }
            }
            Type::Intersection(parts) => {
                for (index, part) in parts.iter().enumerate() {
                    if index > 0 {
                        self.write(" & ");
                    }
                    self.ty(part);
                }
            }
            Type::Pack(parts) => {
                self.write("(");
                for (index, part) in parts.iter().enumerate() {
                    if index > 0 {
                        self.write(", ");
                    }
                    self.ty(part);
                }
                self.write(")");
            }
            Type::Record(members) => {
                if members.is_empty() {
                    self.write("{}");
                    return;
                }
                self.write("{");
                self.newline();
                self.indent += 1;
                for (name, ty) in members {
                    self.start_line();
                    self.write(name);
                    self.write(": ");
                    self.ty(ty);
                    self.write(",");
                    self.newline();
                }
                self.indent -= 1;
                self.start_line();
                self.write("}");
            }
        }
    }
}

/// Whether a statement's text starts with `(`: an assignment or call whose leftmost expression
/// isn't a name, such as `(x :: any).f = v`.
fn starts_with_paren(stmt: &Stmt) -> bool {
    fn leftmost(expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Name(_) => false,
            ExprKind::Field(base, _)
            | ExprKind::Index(base, _)
            | ExprKind::Call(base, _)
            | ExprKind::MethodCall(base, ..) => leftmost(base),
            // Anything else is printed in parentheses where a prefix expression is needed.
            _ => true,
        }
    }
    match &stmt.kind {
        StmtKind::Assign { target, .. } | StmtKind::CompoundAssign { target, .. } => {
            leftmost(target)
        }
        StmtKind::Call(call) => leftmost(call),
        _ => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Quote {
    Double,
    Backtick,
}

/// A double-quoted Luau string literal.
fn quote(text: &str) -> String {
    format!("\"{}\"", escape(text, Quote::Double))
}

fn escape(text: &str, quote: Quote) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '"' if quote == Quote::Double => out.push_str("\\\""),
            '`' if quote == Quote::Backtick => out.push_str("\\`"),
            '{' if quote == Quote::Backtick => out.push_str("\\{"),
            c if c.is_control() => {
                for byte in c.to_string().bytes() {
                    out.push_str(&format!("\\{byte:03}"));
                }
            }
            c => out.push(c),
        }
    }
    out
}

/// Prints one expression, for tests.
#[cfg(test)]
pub(crate) fn print_expr(expr: &Expr) -> String {
    let db = SourceDb::new();
    let mut printer = Printer::new(&db, None);
    printer.expr(expr, 0);
    printer.out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::BinOp;

    #[test]
    fn precedence_adds_only_needed_parentheses() {
        let sum = Expr::binary(BinOp::Add, Expr::name("a"), Expr::name("b"));
        let product = Expr::binary(BinOp::Mul, sum.clone(), Expr::name("c"));
        assert_eq!(print_expr(&product), "(a + b) * c");
        let left = Expr::binary(BinOp::Sub, sum.clone(), Expr::name("c"));
        assert_eq!(print_expr(&left), "a + b - c");
        let right = Expr::binary(BinOp::Sub, Expr::name("c"), sum);
        assert_eq!(print_expr(&right), "c - (a + b)");
        let neg = Expr::unary(UnOp::Neg, Expr::unary(UnOp::Neg, Expr::name("x")));
        assert_eq!(print_expr(&neg), "-(-x)");
        let not = Expr::unary(
            UnOp::Not,
            Expr::binary(BinOp::Eq, Expr::name("a"), Expr::name("b")),
        );
        assert_eq!(print_expr(&not), "not (a == b)");
    }

    #[test]
    fn strings_are_escaped_for_their_quotes() {
        assert_eq!(quote("say \"hi\"\n"), r#""say \"hi\"\n""#);
        assert_eq!(escape("{x} `y`", Quote::Backtick), r"\{x} \`y\`");
        assert_eq!(quote("\u{1}é"), "\"\\001é\"");
    }
}
