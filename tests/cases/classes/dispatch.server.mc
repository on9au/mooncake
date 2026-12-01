// Open classes, overrides and interfaces. Calls whose implementation is known are static; the
// rest go through the metatable.

pub interface Named {
    fn name(self) -> String;
}

pub open class Animal(pub let label: String) {
    pub let mut hp: Number = 100;
}

impl Animal {
    pub open fn speak(self) -> String { "..." }
    pub fn heal(self) { self.hp = 100; }
}

impl Named for Animal {
    fn name(self) -> String { self.label }
}

pub class Dog(label: String, pub let breed: String) : Animal(label);

impl Animal for Dog {
    fn speak(self) -> String { "Woof from ${self.breed} (was ${super.speak()})" }
}

class Robot(pub let serial: Int);

impl Named for Robot {
    open fn name(self) -> String { "robot ${self.serial}" }
}

fn greet(a: Animal) -> String {
    "${a.name()} says ${a.speak()}"
}

fn greetAll(all: Array<Named>) {
    for n in all {
        print("hi ${n.name()}");
    }
}

let dog = Dog("rex", "lab");
dog.hp = 3;
dog.heal();
print(greet(dog), greet(Animal("cat")), dog.hp);
let dogs: MutArray<Dog> = [dog];
greetAll(dogs);
greetAll([Robot(7), Animal("owl")]);

// expect-output: rex says Woof from lab (was ...)	cat says ...	100
// expect-output: hi rex
// expect-output: hi robot 7
// expect-output: hi owl
