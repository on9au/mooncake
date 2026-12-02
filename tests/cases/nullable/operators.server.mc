// `?.` and `?:` in each of their lowered forms.

fn greet(name: String?) -> String {
    "hello ${name ?: "stranger"}"
}

fn flag(b: Bool?) -> Bool {
    b ?: true
}

fn count(xs: MutArray<Int>?) -> Int {
    xs?.push(0);
    xs?.len() ?: -1
}

fn position(s: String?, needle: String) -> Int {
    s?.find(needle) ?: -1
}

fn fallback(s: String?) -> Int {
    let n = s?.len() ?: {
        let base = 10;
        base * 2
    };
    n + 1
}

fn require(s: String?) -> Int {
    let text = s ?: panic("no text");
    text.len()
}

fn upperOf(s: String?) -> String? {
    s?.sub(0, 2)?.upper()
}

// `a?.f ?: d` tests `a` once when `f` can't be nil, and must still fall back when it can.
class Label(let text: String, let note: String?, let lit: Bool);

fn describe(l: Label?) -> String {
    "${l?.text ?: "no label"} / ${l?.note ?: "no note"}"
}

fn isOn(l: Label?) -> Bool {
    l?.lit ?: true
}

let items: MutArray<Int> = [1, 2];
let none: MutArray<Int>? = nil;
print(greet("ann"), greet(nil), flag(false), flag(nil));
print(count(items), count(none), items.len());
print(position("moon", "o"), position(nil, "o"), position("moon", "x"));
print(fallback("abc"), fallback(nil), require("xyz"));
print(upperOf("moon"), upperOf(nil));
let off = Label("tag", nil, false);
print(describe(off), describe(Label("x", "y", true)), describe(nil), isOn(off), isOn(nil));

// expect-output: hello ann	hello stranger	false	true
// expect-output: 3	-1	3
// expect-output: 1	-1	-1
// expect-output: 4	21	3
// expect-output: MO	nil
// expect-output: tag / no note	x / y	no label / no note	false	true
