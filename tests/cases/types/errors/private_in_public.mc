// A module's pub items can't expose its private classes.
class Secret;

pub fn leak() -> Secret {
    Secret()
}

open class Hidden;

pub class Shown : Hidden();

pub sealed class Shape;

class Square : Shape();

pub class Holder(pub let inner: Secret);
