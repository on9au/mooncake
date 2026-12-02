// A `let mut` local that a lambda assigns is never smart cast, and facts about the enclosing
// body's `let mut` locals don't hold inside a lambda.

fn find(name: String) -> String? {
    if name == "" { nil } else { name }
}

let mut name = find("ada");
let reset = || {
    name = nil;
};
if name != nil {
    reset();
    print(name.len());
}

let mut other = find("bo");
if other != nil {
    let later = || print(other.len());
    later();
}
