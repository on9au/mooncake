// Generated from API-Dump version-<hash>. Do not edit.
extern fn print(..args: Unknown);
extern fn panic(msg: String) -> Never;
extern let workspace: Workspace;

extern class Instance {
    @thread_safety(ReadSafe) let mut Name: String;
    @thread_safety(ReadSafe) let mut Parent: Instance?;
    @thread_safety(Safe) fn FindFirstChild(name: String, recursive: Bool = false) -> Instance?;
    @hidden @thread_safety(Safe) fn IsA(className: String) -> Bool;
    @yields @thread_safety(Unsafe) fn WaitForChild(name: String) -> Instance;
    fn findChild<T>(name: String) -> T?;
}

@creatable extern class Part : FormFactorPart {}
@service @context(server) extern class Players : Instance {}

extern class Array<T> {
    fn len() -> Int;
    fn first() -> T?;
}
extern class MutArray<T> : Array<T> {
    fn push(value: T);
}

extern class Vector3 {
    static let zero: Vector3;
    static fn fromAxis(axis: Enum.Axis) -> Vector3;
    constructor(x: Number = 0, y: Number = 0, z: Number = -1.5);
    let X: Number;
    operator +(other: Vector3) -> Vector3;
    operator *(scale: Number) -> Vector3;
    operator -() -> Vector3;
    operator ==(other: Vector3) -> Bool;
    operator <(other: Vector3) -> Bool;
    operator <=(other: Vector3) -> Bool;
}

extern namespace math {
    let pi: Number;
    fn floor(x: Number) -> Int;
    fn max(..values: Number) -> Number;
}

extern namespace task {
    @yields fn wait(seconds: Number = 0) -> Number;
}

@deprecated("use Enum.Material")
extern namespace Enum {
    class Material {
        static let WoodPlanks: Material;
    }
    namespace Nested {
        let depth: Int;
    }
}
