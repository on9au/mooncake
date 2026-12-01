// Arms that can never run are warnings; the program still compiles.

let n = 2;
let text = when n {
    1 => "one",
    else => "other",
    2 => "two",
};
let flag = true;
let word = when flag {
    true => "yes",
    false => "no",
    true => "again",
};
print(text, word);

// expect-output: other	yes
