let empty = "";
let plain = "hello, world";
let escapes = "tab\tnewline\nbackslash\\quote\"dollar\$";
let unicode = "\u{1F600} \u{e9} \u{0}";
let money = "costs $5, or $ alone, or $";
let short = "hi $name and $self and $_x!";
let shortEndsAtNonWord = "$name.len() $a-$b";
let full = "hp: ${self.hp} of ${max}";
let braces = "${ when x { is A => { 1 } else => 2 } }";
let nested = "outer ${ "inner ${ "deepest" } " } done";
let escaped = "\${not} \$interpolated";
let multiLine = "sum: ${
    a + b
}";
