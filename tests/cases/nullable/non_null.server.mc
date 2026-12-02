// `!!` in each of its lowered forms, and the smart cast it leaves on a local.

class Box(pub let label: String?);

fn shout(name: String?) -> String {
    let loud = name!!.upper();
    // `name` is a `String` from here on.
    "${loud} (${name.len()})"
}

fn firstWord(words: Array<String>) -> String {
    words[0]!!
}

fn labelOf(box: Box) -> Int {
    box.label!!.len()
}

fn check(x: Int?) -> Int {
    x!!;
    x + 1
}

fn bigEnough(xs: Array<Int>) -> Bool {
    xs.len() > 1 && xs[1]!! > 10
}

print(shout("moon"), firstWord(["cake", "pie"]), labelOf(Box("tag")), check(41));
print(bigEnough([1, 20]), bigEnough([1, 2]), bigEnough([1]) || true);

// expect-output: MOON (4)	cake	3	42
// expect-output: true	false	true
