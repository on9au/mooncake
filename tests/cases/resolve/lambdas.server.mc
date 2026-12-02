// Lambda parameters are locals of the enclosing body; a lambda sees the locals around it.

fn outer(limit: Int) -> Int {
    let mut total = 0;
    let add = |x: Int| {
        total += x;
    };
    let scale = |x: Int| -> Int { x * limit };
    add(scale(2));
    total
}

let x = 1;
let shadow = |x: Int| x + 1;
print(shadow(x), outer(3));
