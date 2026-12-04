// Mistakes in the lifetime syntax.

fn f(part: Part) {
    scope(part) {
        print(1);
    }
    scope(until part) {}
    on part.Touched |hit| print(hit);
    on {
        print(2);
    }
    defer print(3);
    let x = own;
}

scoped fn g() {}

scoped(until: 1 class C {}
