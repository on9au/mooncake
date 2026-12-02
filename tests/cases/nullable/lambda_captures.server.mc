// Smart casts and lambdas: a lambda may run at any time, so facts about the enclosing body's
// `let mut` locals don't hold inside it, but facts about immutable locals do.

fn find(name: String) -> String? {
    if name == "" { nil } else { name }
}

let found = find("ada");
if found != nil {
    let greet = || print("hi ${found.upper()}");
    greet();
}
// expect-output: hi ADA

// A lambda's own checks narrow inside it.
let mut current = find("bo");
let shout = || {
    let snapshot = current;
    if snapshot != nil {
        print(snapshot.upper());
    }
};
shout();
// expect-output: BO
current = nil;
shout();

// A local no lambda assigns is still narrowed after a lambda reads it.
let mut label = find("x");
let read = || print(label ?: "none");
if label != nil {
    print(label.len());
}
read();
// expect-output: 1
// expect-output: x
