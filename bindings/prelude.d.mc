// The prelude: the built-in types and functions every mooncake file can use (DESIGN.md §5).
//
// The compiler knows the types below by name: `Int`, `Number`, `String`, `Bool`, `Unit`, `Never`,
// `Unknown`, `Array`, `MutArray`, `Map`, `MutMap`, `Result`, `Ok`, `Err`, `Destroyable` and
// `Scope`. It also knows every method declared on them, because each one lowers to its own Luau
// code. Positions are 0-based.

/// The type of a function that returns nothing.
extern class Unit {}

/// The type of an expression that never produces a value: `return`, `break`, `panic(…)`.
extern class Never {}

/// Any value, such as one loaded from a DataStore. `is` tests narrow it: `if v is Int { … }`.
extern class Unknown {}

/// The outcome of something that can fail in normal operation: a value of type `T`, or an error
/// of type `E`, which must be a sealed class. `?` passes an error on to the caller.
extern class Result<T, E> {
    /// The value, or `nil` for an error.
    fn ok() -> T?;
    /// The value, or `default` for an error.
    fn unwrapOr(default: T) -> T;
    /// The value. An error is a bug here: it stops with `message`.
    fn expect(message: String) -> T;
}

/// A successful `Result`: `Ok(value)` makes one, and `r is Ok` tests for one.
extern class Ok {}

/// A failed `Result`: `Err(error)` makes one, and `r is Err` tests for one.
extern class Err {}

/// Anything that holds resources and cleans them up in `destroy`: a scoped class, a `Scope`, or a
/// class that implements it by hand. A scope owns it with `own`. In Luau the method is named
/// `Destroy`, like `Instance:Destroy()`.
extern interface Destroyable {
    /// Cleans up what the object holds. Calling it again must do nothing.
    fn destroy(self);
}

/// A scope as a value, for a lifetime no block or class fits, such as a round kept in a field.
/// It owns what's added to it and cleans everything up, last added first, when it's destroyed.
extern class Scope {
    /// A scope that ends when it's destroyed.
    constructor();
    /// A scope that also ends when `instance` is destroyed or, for a player or a character, when
    /// the player leaves or the character is replaced.
    static fn until(instance: Instance) -> Scope;
    /// Owns `value` and returns it: a `Connection`, which is disconnected, an `Instance`, which is
    /// destroyed, a `Destroyable`, or a `fn()`, which is called.
    fn add<T>(value: T) -> T;
    /// Ends the scope, cleaning up what it owns. Calling it again does nothing.
    fn destroy();
}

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
    /// The integer the text spells, or `nil` when it isn't one: `"42".toInt()`.
    fn toInt() -> Int?;
    /// The number the text spells, or `nil` when it isn't one: `"2.5".toNumber()`.
    fn toNumber() -> Number?;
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
    /// Calls `action` with each element, in order.
    fn forEach(action: fn(T));
    /// A new array of `transform` applied to each element.
    fn map<U>(transform: fn(T) -> U) -> MutArray<U>;
    /// A new array of the elements `predicate` accepts, in order.
    fn filter(predicate: fn(T) -> Bool) -> MutArray<T>;
    /// Whether `predicate` accepts some element. Stops at the first one.
    fn any(predicate: fn(T) -> Bool) -> Bool;
    /// Whether `predicate` accepts every element. Stops at the first it rejects.
    fn all(predicate: fn(T) -> Bool) -> Bool;
    /// The first element `predicate` accepts, or `nil`.
    fn find(predicate: fn(T) -> Bool) -> T?;
    /// The position of the first element `predicate` accepts, or `nil`.
    fn findIndex(predicate: fn(T) -> Bool) -> Int?;
    /// Combines the elements in order, starting from `initial`: `combine(combine(initial, a), b)`.
    fn fold<A>(initial: A, combine: fn(A, T) -> A) -> A;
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
    /// Sorts the elements in place, so that `less(a, b)` holds for no `b` before an `a`. It must be
    /// a strict order: `less(x, x)` is false. The sort isn't stable.
    fn sort(less: fn(T, T) -> Bool);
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
    /// Calls `action` with each key and its value, in no particular order.
    fn forEach(action: fn(K, V));
    /// A new map of the entries `predicate` accepts.
    fn filter(predicate: fn(K, V) -> Bool) -> MutMap<K, V>;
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
