// The rules on impl blocks: what each kind may hold, modifiers, signatures and abstract methods.

interface Named {
    fn name(self) -> String;
    fn tag(self) -> String;
}

open class Animal(pub let label: String);

impl Animal {
    open fn speak(self) -> String { "..." }
    fn heal(self) {}
    final fn rest(self) {}
    abstract fn eat(self);
    fn sleep(self);
}

impl Named for Animal {
    fn name(self) -> String { self.label }
    fn extra(self) {}
}

class Dog(label: String) : Animal(label);

impl Dog {
    fn speak(self) -> String { "woof" }
    fn label(self) -> String { "dog" }
}

impl Animal for Dog {
    fn heal(self) {}
    fn speak(self, loud: Bool) -> String { "WOOF" }
    pub fn rest(self) {}
    open fn missing(self) {}
}

abstract class Shape;

impl Shape {
    abstract fn area(self) -> Number;
    abstract fn perimeter(self) -> Number;
}

class Square(let side: Number) : Shape();

impl Shape for Square {
    fn area(self) -> Number { self.side * self.side }
}
