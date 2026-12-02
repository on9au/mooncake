// A sealed class's subclasses must be final or sealed, so its set of cases stays closed.

sealed class Shape;
class Circle(let r: Number) : Shape();
sealed class Polygon : Shape();
class Square(let side: Number) : Polygon();

open class Blob : Shape();
abstract class Splat : Polygon();
