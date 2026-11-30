// The class graph: superclasses, cycles and impl block headers.

interface Named {
    fn name(self) -> String;
}

interface Loud : Named {
    fn shout(self);
}

class Point;
interface Odd : Point {}

class Point3 : Point();
class Strange : Named();
class Text : String();

open class A : B();
open class B : A();

interface I : J {}
interface J : I {}

impl Named {}
impl String {}

open class Animal;
class Dog : Animal();
class Cat : Animal();
class Rock;

impl Named for Animal {
    fn name(self) -> String { "animal" }
}

impl Dog for Cat {}
impl Point for Point {}

impl Named for Dog {}
impl Named for Dog {}

impl Loud for Cat {                        // fine: Cat inherits Animal's `impl Named`
    fn shout(self) {}
}

impl Loud for Rock {
    fn shout(self) {}
}
