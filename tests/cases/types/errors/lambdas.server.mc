// Mistakes with lambdas and function values.

fn apply(f: fn(Int) -> Int, x: Int) -> Int {
    f(x)
}

fn twice(f: fn(Int, Int) -> Int) -> Int {
    f(1, 2)
}

class Counter {
    pub let mut count: Int = 0;
}

impl Counter {
    pub fn bump(self) {
        self.count += 1;
    }
}

// The parameter types come from the expected function type, or must be written.
let unknown = |x| x + 1;
// Wrong parameter count.
print(twice(|x| x));
// The body doesn't match the result type.
print(apply(|x| "text", 1));
// A lambda that waits where the function type can't yield.
print(apply(|x| {
    await task.wait(1);
    x
}, 1));
// Both kinds of result from one lambda.
let mixed = |n: Int| {
    if n > 0 {
        return "positive";
    }
    n
};
// A lambda without a result can't `return` a value.
let silent: fn(Int) = |n| {
    return n;
};
// Methods, generic and overloaded functions aren't values.
let counter = Counter();
let bump = counter.bump;
let pick = math.max;
// `print` takes any number of arguments, so it needs a function type to fit.
let say = print;
// A result is never dropped: `fn(Int) -> Int` isn't a `fn(Int)`.
fn double(x: Int) -> Int {
    x * 2
}
let drop: fn(Int) = double;
// A nullable function value must be checked before it's called.
let maybe: (fn())? = nil;
maybe();
// A yielding function value must be awaited.
let wait: fn() yields = || {
    await task.wait(1);
};
wait();
// `xs.map` can't infer its result from a lambda whose body fails.
let xs = [1, 2];
let words = xs.map(|x| missing(x));
