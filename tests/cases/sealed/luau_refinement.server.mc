// Narrowing by type tests where Luau's refinement differs from the checker's: tests that check
// for nil first, locals whose smart cast Luau doesn't see, and field writes through a sealed type
// that start a Luau statement with `(`.

sealed class Shape { pub let mut hits: Int = 0; }
class Circle(pub let r: Number) : Shape();
class Square(pub let side: Number) : Shape();

// The old solver can't narrow `s` in the final `else` past `s ~= nil and s.__tag == "Circle"`.
fn nilLast(s: Shape?) -> Number {
    when s {
        is Circle => s.r,
        nil => 0,
        is Square => s.side,
    }
}

fn hit(s: Shape) {
    let before = s.hits;
    s.hits = before + 1;
}

// `shape` is non-nil from its initializer, which Luau doesn't see.
let mut shape: Shape? = Circle(2);
if shape is Circle {
    print(shape.r);
}
let size = when shape {
    nil => 0,
    is Circle => shape.r,
    is Square => shape.side,
};
let noNil = when shape {
    is Circle => shape.r,
    is Square => shape.side,
};
let square: Shape = Square(3);
print(size, noNil, nilLast(square), nilLast(nil));
hit(square);
square.hits = square.hits + 1;
print(square.hits);

// expect-output: 2
// expect-output: 2	2	3	0
// expect-output: 2
