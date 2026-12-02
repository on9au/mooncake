// Names declared twice, prelude names reused, and reserved names.

fn twice() {}
fn twice() {}

class Point(x: Number, x: Number);

class Pair(pub let a: Int) {
    let a: Int = 1;
}

fn params(a: Int, a: Int) {}

fn loops() {
    for (k, k) in [1] {}
}

fn print() {}

class String;

class Roblox;

class Workspace;

fn __secret() {}

fn locals() {
    let __tmp = 1;
}
