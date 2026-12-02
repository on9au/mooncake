// Type packs: only last among the type parameters, and only spread into a function type or a
// function's result.

extern class Relay<..T> {
    fn listen(callback: fn(..T));
    fn wait() -> ..T;
    fn fire(values: T);
    fn spread(values: ..T);
    fn early(callback: fn(..T, Int));
}

extern class Wrong<..A, B> {
    fn take(value: B);
}

extern fn notPack<T>(callback: fn(..T));
