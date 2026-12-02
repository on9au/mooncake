// `await` and the `yields` effect.

fn missing() {
    task.wait(1);
}

fn needless() {
    await print("hi");
    let n = await 5;
}

pub fn undeclared() {
    await task.wait(1);
}

fn inferred() {
    await task.wait(1);
}

fn caller() {
    inferred();
}

class Loader(pub let delay: Number) {
    init {
        await task.wait(self.delay);
    }
}

pub interface Source {
    fn load(self) yields -> String;
}

class Disk;

impl Source for Disk {
    fn load(self) -> String { "disk" }
}

pub open class Base;

impl Base {
    pub open fn step(self) {}
}

class Derived : Base();

impl Base for Derived {
    fn step(self) yields {
        await task.wait(0);
    }
}
