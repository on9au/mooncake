// The prelude: the built-in types and functions every mooncake file can use (DESIGN.md §5).
//
// The compiler knows the classes below by name: `Int`, `Number`, `String`, `Bool`, `Unit`,
// `Never`, `Unknown`, `Array`, `MutArray`, `Map` and `MutMap`. Their methods are declared as the
// type checker comes to need them.

/// The type of a function that returns nothing.
extern class Unit {}

/// The type of an expression that never produces a value: `return`, `break`, `panic(…)`.
extern class Never {}

/// Any value. Only declaration files may use it.
extern class Unknown {}

/// `true` or `false`.
extern class Bool {}

/// An IEEE double.
extern class Number {}

/// A number known to be integral, exact up to 2^53.
extern class Int : Number {}

/// Text.
extern class String {}

/// A read-only view of a dense list.
extern class Array<T> {}

/// A mutable dense list.
extern class MutArray<T> : Array<T> {}

/// A read-only view of a map.
extern class Map<K, V> {}

/// A mutable map.
extern class MutMap<K, V> : Map<K, V> {}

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
