// Results through lambdas, function types and methods, and `?.` mapping a result's value.

sealed class ParseError;
class Empty : ParseError();
class NotADigit(let text: String) : ParseError();

fn digit(text: String) -> Result<Int, ParseError> {
    when text {
        "" => Err(Empty()),
        "0" => Ok(0),
        "1" => Ok(1),
        "2" => Ok(2),
        else => Err(NotADigit(text)),
    }
}

fn describe(text: String) -> String {
    let r = digit(text);
    when r {
        is Ok => "ok ${r.value}",
        is Err => when r.error {
            is Empty => "empty",
            is NotADigit => "not a digit: ${r.error.text}",
        },
    }
}
print(describe("2"), describe(""), describe("x"));
// expect-output: ok 2	empty	not a digit: x

// A function type may return a result, and `?` in a lambda returns from the lambda.
fn both(parse: fn(String) -> Result<Int, ParseError>, a: String, b: String) -> Result<Int, ParseError> {
    let x = parse(a)?;
    let y = parse(b)?;
    Ok(x * 10 + y)
}

let doubled = |text: String| -> Result<Int, ParseError> {
    let d = digit(text)?;
    Ok(d * 2)
};
print(both(digit, "1", "2").unwrapOr(-1), both(doubled, "1", "2").unwrapOr(-1), both(doubled, "1", "?").unwrapOr(-1));
// expect-output: 12	24	-1

// Methods that return results, called statically and through the metatable.
open class Reader(let text: String);
class Shouting(text: String) : Reader(text);

impl Reader {
    open fn first(self) -> Result<String, ParseError> {
        if self.text.len() == 0 { return Err(Empty()); }
        Ok(self.text.sub(0, 1))
    }
    fn firstDigit(self) -> Result<Int, ParseError> {
        digit(self.first()?)
    }
}

impl Reader for Shouting {
    fn first(self) -> Result<String, ParseError> {
        // `?.` would map the result; parentheses propagate first.
        Ok((super.first()?).upper())
    }
}

let readers: Array<Reader> = [Reader("1a"), Shouting("ab"), Reader("")];
for reader in readers {
    print(reader.first().unwrapOr("-"), reader.firstDigit().ok() ?: -1);
}
// expect-output: 1	1
// expect-output: A	-1
// expect-output: -	-1

// `?.` maps the value: a field, a method, and a method returning a result, whose outcome becomes
// the outcome.
class Box(let label: String);

fn box(text: String) -> Result<Box, ParseError> {
    if text.len() == 0 { return Err(Empty()); }
    Ok(Box(text))
}

let label = box("crate")?.label;
let loud = box("crate")?.label?.upper();
let missing = box("")?.label;
let parsed = box("2")?.label?.len();
print(label.unwrapOr("?"), loud.unwrapOr("?"), missing.unwrapOr("?"), parsed.unwrapOr(-1));
// expect-output: crate	CRATE	?	1

impl Box {
    fn digit(self) -> Result<Int, ParseError> {
        digit(self.label)
    }
}
let flat = box("1")?.digit();
let flatMissing = box("x")?.digit();
print(flat.unwrapOr(-1), flatMissing.unwrapOr(-1));
// expect-output: 1	-1
