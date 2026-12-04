// Scoped classes and `Destroyable` (§3.14).

pub scoped class Turret;

impl Destroyable for Turret {
    fn destroy(self) {
        print("by hand");
    }
}

pub open scoped class Round;
pub class Practice : Round();

pub open class Handle;

impl Destroyable for Handle {
    fn destroy(self) {}
}

pub scoped class Wrapped : Handle();

pub scoped(until: 5) class Bad;
