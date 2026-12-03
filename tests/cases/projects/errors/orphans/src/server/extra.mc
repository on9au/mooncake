// A sealed class's cases stay in its file, impl blocks follow the orphan rule, and a private
// method can't be overridden from another file.
import shared.shapes.{Shape, Base, Named};

class Square(let side: Number) : Shape();

impl Named for Base {
    fn name(self) -> String {
        "base"
    }
}

impl Base {
    fn extra(self) {}
}

class Mine : Base();

impl Base for Mine {
    fn hidden(self) -> Int {
        2
    }
}
