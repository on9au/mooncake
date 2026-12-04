// Strings: interpolation, escapes and the built-in methods. Positions are 0-based.

let name = "moon";
let count = 3;
let ready = true;
let maybe: Int? = nil;
print("hi $name, ${count + 1} cakes, ready=${ready}, ${maybe}");
print("braces { } and \$name and \"quotes\" and a tab:\tend");
print("costs $5");
let s = "Hello, world";
print(s.len(), s.upper(), s.lower());
print(s.sub(0, 5), s.sub(7, 12));
print(s.find("world"), s.find("xyz"), s.contains("lo, "));
print("ab".rep(3), "a,b,c".split(",").len());
print("apple" < "banana", "b" >= "a", s == "Hello, world");

// expect-output: hi moon, 4 cakes, ready=true, nil
// expect-output: braces { } and $name and "quotes" and a tab:	end
// expect-output: costs $5
// expect-output: 12	HELLO, WORLD	hello, world
// expect-output: Hello	world
// expect-output: 7	nil	true
// expect-output: ababab	3
// expect-output: true	true	true

// Parsing numbers: `nil` when the text isn't one.
print("42".toInt() ?: -1, "4.5".toInt() ?: -1, "x".toInt() ?: -1, "4.5".toNumber() ?: -1);
// expect-output: 42	-1	-1	4.5
