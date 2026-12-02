// Names that don't resolve, and names of the wrong kind.

interface Greeter {
    fn greet(self);
}

class Counter(start: Int) {
    let mut count: Int = start;
    let doubled: Int = count * 2;          // a field, but initializers see only ctor params
}

impl Counter {
    fn bump(self) { count += 1; }          // fields are reached through `self`
}

let mut banner = "hi";
let size = banner.len();

fn show() {
    print(banner);                         // a script's `let mut`s aren't visible in items
    print(size);                           // nor its `let`s set to a computed value
    print(missing);
    let g = Greeter;
    let m = math;
    let x: Vector = 1;
    let y: print = 2;
    let z: math = 3;
    let w: math.Tau = 4;
    print(math.tau);
    let u: Unknown = 5;
}
