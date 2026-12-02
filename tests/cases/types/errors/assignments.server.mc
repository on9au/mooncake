// Assignments to things that can't change.

fn update(x: Int) {
    x = 2;
}

let fixed = 1;
fixed = 2;
let view: Array<Int> = [1, 2];
view[0] = 3;
let lookup: Map<String, Int> = MutMap();
lookup["a"] = 1;
for i in 0..3 {
    i = 5;
}
let mut total = 0;
total /= 2;
let mut text = "a";
text += "b";
let xs: MutArray<Int> = [1];
xs[0] += 1;
total = 2.5;
let mut count: Int = 0;
count = 2.5;
let LIMIT = 3;
fn raise() {
    LIMIT = 4;
}
