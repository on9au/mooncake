fn notExtern();
class AlsoNot {}
extern let withValue: Int = 3;
extern fn withBody() { }
extern class Thing {
    extern fn doubled();
    operator &&(other: Thing) -> Bool;
    operator +(other: Thing);
    class Nested {}
    fn ok() -> Int;
}
extern namespace ns {
    static fn s();
    constructor();
}
extern static let s: Int;
extern fn defaults(a: Int = x, b: Int = -1, ..rest: Int);
extern fn last() -> Int
