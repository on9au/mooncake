// Type tests in their less common positions: on `self` and fields, negated arms, several
// conditions in one arm, `when` statements, mutable and computed subjects, and `specialize`
// with statements in its arms.

pub sealed class Expr;
pub class Lit(pub let value: Int) : Expr();
pub class Neg(pub let inner: Expr) : Expr();
pub class Add(pub let left: Expr, pub let right: Expr) : Expr();
pub class Hole : Expr();

impl Expr {
    pub fn isLeaf(self) -> Bool {
        self is Lit || self is Hole
    }

    pub fn eval(self) -> Int {
        when self {
            is Lit => self.value,
            is Neg => -self.inner.eval(),
            is Add => self.left.eval() + self.right.eval(),
            is Hole => 0,
        }
    }
}

class Holder(pub let expr: Expr?);

impl Holder {
    pub fn litValue(self) -> Int {
        if self.expr is Lit { self.expr.value } else { -1 }
    }
}

fn simple(e: Expr) -> String {
    when e {
        is Lit, is Hole => "leaf",
        !is Add => "unary",
        else => "binary",
    }
}

fn notNeg(e: Expr?) -> String {
    when e {
        !is Neg => "not a negation",
        is Neg => "negation of ${e.inner.eval()}",
    }
}

fn make(n: Int) -> Expr {
    if n > 0 { Lit(n) } else { Hole() }
}

fn count(e: Expr) {
    let mut current = e;
    when current {
        is Neg => {
            current = current.inner;
            print("unwrapped to ${current.eval()}");
        }
        is Lit => print("literal"),
        is Add => print("sum"),
        is Hole => print("hole"),
    }
}

fn computed(n: Int) -> Int {
    when make(n) {
        is Lit => 1,
        else => 0,
    }
}

fn double(e: Expr) -> Int {
    // FAST PATH: literals are the common case and need no recursion.
    specialize e {
        is Lit => {
            let v = e.value;
            v * 2
        }
        else => {
            let v = e.eval();
            v + v
        }
    }
}

let sum = Add(Lit(2), Neg(Lit(5)));
print(sum.eval(), sum.isLeaf(), Hole().isLeaf(), simple(sum), simple(Neg(Hole())), simple(Lit(1)));
print(notNeg(nil), notNeg(Neg(Lit(3))), Holder(Lit(9)).litValue(), Holder(nil).litValue());
count(Neg(Lit(4)));
count(Hole());
print(computed(3), computed(0), double(Lit(21)), double(sum));

// expect-output: -3	false	true	binary	unary	leaf
// expect-output: not a negation	negation of 3	9	-1
// expect-output: unwrapped to 4
// expect-output: hole
// expect-output: 1	0	42	-6
