pub sealed class Shape;

pub class Circle(pub let r: Number) : Shape();

pub open class Base;

pub interface Named {
    fn name(self) -> String;
}

impl Base {
    open fn hidden(self) -> Int {
        1
    }
}
