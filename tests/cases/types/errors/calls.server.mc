// Calls with the wrong arguments, calls of things that aren't functions, and members that
// don't exist.

fn add(a: Int, b: Int) -> Int {
    a + b
}

let s = "moon";
let a = add(1);
let b = add(1, 2, 3);
let c = s.length();
let d = s.len;
let e = s();
let f = add;
let g = math.max();
let h = Int();
let maybe: String? = nil;
let i = maybe.len();
