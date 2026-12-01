// The prelude: the built-in types and functions every mooncake file can use (DESIGN.md §5).
//
// The compiler knows the classes below by name: `Int`, `Number`, `String`, `Bool`, `Unit`,
// `Never`, `Unknown`, `Array`, `MutArray`, `Map` and `MutMap`. It also knows every method declared
// on them, because each one lowers to its own Luau code. Positions are 0-based.

/// The type of a function that returns nothing.
extern class Unit {}

/// The type of an expression that never produces a value: `return`, `break`, `panic(…)`.
extern class Never {}

/// Any value. Only declaration files may use it.
extern class Unknown {}

/// `true` or `false`.
extern class Bool {}

/// An IEEE double.
extern class Number {
    /// Rounds down.
    fn floor() -> Int;
    /// Rounds up.
    fn ceil() -> Int;
    /// Rounds to the nearest integer, halves away from zero.
    fn round() -> Int;
    /// Rounds towards zero.
    fn trunc() -> Int;
    /// Floor division: the quotient rounded down.
    fn div(other: Number) -> Int;
    /// The absolute value.
    fn abs() -> Number;
}

/// A number known to be integral, exact up to 2^53.
extern class Int : Number {}

/// Text, as bytes.
extern class String {
    /// The length in bytes.
    fn len() -> Int;
    /// The text with ASCII letters in upper case.
    fn upper() -> String;
    /// The text with ASCII letters in lower case.
    fn lower() -> String;
    /// The bytes from `start` up to, but not including, `end`.
    fn sub(start: Int, end: Int) -> String;
    /// The position of the first occurrence of `needle`, matched as plain text.
    fn find(needle: String) -> Int?;
    /// Whether `needle` occurs, matched as plain text.
    fn contains(needle: String) -> Bool;
    /// The text repeated `n` times.
    fn rep(n: Int) -> String;
    /// The pieces between occurrences of `separator`.
    fn split(separator: String) -> MutArray<String>;
}

/// A read-only view of a dense list.
extern class Array<T> {
    /// The number of elements.
    fn len() -> Int;
    /// Whether there are no elements.
    fn isEmpty() -> Bool;
    /// The first element, or `nil` when empty.
    fn first() -> T?;
    /// The last element, or `nil` when empty.
    fn last() -> T?;
    /// Whether an element equals `value`.
    fn contains(value: T) -> Bool;
    /// The position of the first element equal to `value`.
    fn indexOf(value: T) -> Int?;
    /// Each position with its element. Only valid as a loop's iterable:
    /// `for (i, x) in xs.enumerate() { … }`.
    fn enumerate() -> Unknown;
}

/// A mutable dense list.
extern class MutArray<T> : Array<T> {
    /// Appends `value`.
    fn push(value: T);
    /// Removes and returns the last element, or `nil` when empty.
    fn pop() -> T?;
    /// Inserts `value` at `index`, moving the later elements up. `index` may equal `len()`.
    fn insert(index: Int, value: T);
    /// Removes and returns the element at `index`, or `nil` when there's none.
    fn removeAt(index: Int) -> T?;
    /// Removes every element.
    fn clear();
}

/// A read-only view of a map.
extern class Map<K, V> {
    /// Whether `key` has a value.
    fn containsKey(key: K) -> Bool;
    /// The keys, in no particular order.
    fn keys() -> MutArray<K>;
    /// The values, in no particular order.
    fn values() -> MutArray<V>;
}

/// A mutable map.
extern class MutMap<K, V> : Map<K, V> {
    /// An empty map. Its type comes from the context: `let m: MutMap<String, Int> = MutMap();`.
    constructor();
    /// Removes `key` and its value.
    fn remove(key: K);
    /// Removes every key.
    fn clear();
}

/// Prints its arguments to the output, separated by spaces.
extern fn print(..args: Unknown);

/// Prints its arguments to the output as a warning.
extern fn warn(..args: Unknown);

/// Stops with an error. For bugs only: expected failures are values (lowers to Luau `error`).
extern fn panic(message: String) -> Never;

/// Luau's `math` library.
extern namespace math {
    let pi: Number;
    let huge: Number;
    fn abs(x: Number) -> Number;
    fn sqrt(x: Number) -> Number;
    fn floor(x: Number) -> Int;
    fn ceil(x: Number) -> Int;
    fn round(x: Number) -> Int;
    fn min(first: Number, ..rest: Number) -> Number;
    fn max(first: Number, ..rest: Number) -> Number;
    fn clamp(x: Number, min: Number, max: Number) -> Number;
    fn sin(x: Number) -> Number;
    fn cos(x: Number) -> Number;
    fn tan(x: Number) -> Number;
    fn atan2(y: Number, x: Number) -> Number;
    fn exp(x: Number) -> Number;
    fn log(x: Number) -> Number;
}
