// Lambdas, function types and named functions as values.

fn apply(f: fn(Int) -> Int, x: Int) -> Int {
    f(x)
}

fn double(x: Int) -> Int {
    x * 2
}

fn compose(f: fn(Int) -> Int, g: fn(Int) -> Int) -> fn(Int) -> Int {
    |x| g(f(x))
}

fn adder(n: Int) -> fn(Int) -> Int {
    |x| x + n
}

class Button(pub let label: String) {
    pub let mut onClick: (fn(String))? = nil;
}

impl Button {
    pub fn click(self) {
        let handler = self.onClick;
        if handler != nil {
            handler(self.label);
        }
    }
}

let triple = |x: Int| x * 3;
print(apply(double, 4), apply(triple, 4), apply(|x| x + 1, 4));
// expect-output: 8	12	5
let both = compose(double, adder(10));
print(both(1), adder(5)(5));
// expect-output: 12	10

// A lambda's result type comes from its body, or from a `return`.
let classify = |n: Int| {
    if n < 0 {
        return "negative";
    }
    if n == 0 { "zero" } else { "positive" }
};
print(classify(-3), classify(0), classify(7));
// expect-output: negative	zero	positive
let pick = |n: Int| -> String {
    when {
        n > 1 => "many",
        else => "few",
    }
};
print(pick(2));
// expect-output: many

// Captured locals are shared with the lambda.
let mut count = 0;
let bump = || {
    count += 1;
};
bump();
bump();
print(count);
// expect-output: 2

let button = Button("ok");
button.onClick = |label| print("clicked $label");
button.click();
// expect-output: clicked ok

// A function value stands in for a function type that also allows yielding, or that takes a
// wider parameter.
let wait: fn(Int) yields -> Int = double;
let wide: fn(Int) -> Number = double;
print(await wait(3), wide(1));
// expect-output: 6	2
let show: fn(String) = print;
show("shown");
// expect-output: shown
