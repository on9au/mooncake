// Roblox data types and libraries, written by hand as a minimal subset (DESIGN.md §5). The bindings
// generator binds engine members whose types are data types declared here.

/// A point or direction in 3D space.
extern class Vector3 {
    constructor(x: Number, y: Number, z: Number);
    let X: Number;
    let Y: Number;
    let Z: Number;
    /// The length.
    let Magnitude: Number;
    /// The vector scaled to length 1.
    let Unit: Vector3;
    static let zero: Vector3;
    static let one: Vector3;
    static let xAxis: Vector3;
    static let yAxis: Vector3;
    static let zAxis: Vector3;
    fn Dot(other: Vector3) -> Number;
    fn Cross(other: Vector3) -> Vector3;
    /// The point `alpha` of the way from this one to `goal`.
    fn Lerp(goal: Vector3, alpha: Number) -> Vector3;
    operator +(other: Vector3) -> Vector3;
    operator -(other: Vector3) -> Vector3;
    operator *(scale: Number) -> Vector3;
    operator *(other: Vector3) -> Vector3;
    operator /(divisor: Number) -> Vector3;
    operator -() -> Vector3;
}

/// A position and an orientation.
extern class CFrame {
    /// A frame at a position, with no rotation.
    constructor(x: Number, y: Number, z: Number);
    let Position: Vector3;
    let LookVector: Vector3;
    let RightVector: Vector3;
    let UpVector: Vector3;
    static let identity: CFrame;
    /// A frame at `at`, facing `target`.
    static fn lookAt(at: Vector3, target: Vector3) -> CFrame;
    fn Inverse() -> CFrame;
    /// The point `alpha` of the way from this frame to `goal`.
    fn Lerp(goal: CFrame, alpha: Number) -> CFrame;
    operator *(other: CFrame) -> CFrame;
    operator *(point: Vector3) -> Vector3;
    operator +(offset: Vector3) -> CFrame;
    operator -(offset: Vector3) -> CFrame;
}

/// A colour, with each channel from 0 to 1.
extern class Color3 {
    constructor(r: Number, g: Number, b: Number);
    let R: Number;
    let G: Number;
    let B: Number;
    /// A colour from channels from 0 to 255.
    static fn fromRGB(r: Int, g: Int, b: Int) -> Color3;
    /// The colour `alpha` of the way from this one to `goal`.
    fn Lerp(goal: Color3, alpha: Number) -> Color3;
}

/// The task scheduler.
extern namespace task {
    /// Waits for `seconds`, at least one frame, and returns how long it waited.
    @yields fn wait(seconds: Number = 0) -> Number;
}
