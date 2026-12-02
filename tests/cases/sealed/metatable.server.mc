// Sealed hierarchies that can't be tagged keep metatables: one with an interface impl, and one
// whose root has a superclass. `is` and `when` compare metatables, and smart casts become casts.

pub interface Named {
    fn name(self) -> String;
}

pub sealed class Token(pub let text: String);

impl Named for Token {
    fn name(self) -> String { "token ${self.text}" }
}

pub class Word(text: String) : Token(text);
pub class Num(text: String, pub let value: Number) : Token(text);

pub open class Entity(pub let id: Int);

pub sealed class Event(id: Int) : Entity(id);
pub class Spawn(id: Int, pub let at: Number) : Event(id);
pub class Despawn(id: Int) : Event(id);

fn describe(t: Token?) -> String {
    when t {
        nil => "nothing",
        is Word => "word ${t.text}",
        is Num => "number ${t.value}",
    }
}

fn value(t: Token) -> Number {
    if t is Num { t.value } else { -1 }
}

fn position(e: Event) -> Number {
    when e {
        is Spawn => e.at,
        is Despawn => -1,
    }
}

fn total(names: Array<Named>) -> Number {
    let mut sum: Number = 0;
    for n in names {
        // FAST PATH: numbers carry their value; skip formatting the name.
        sum += specialize n {
            is Num => n.value,
            else => n.name().len(),
        };
    }
    sum
}

print(describe(Word("hi")), describe(Num("2", 2)), describe(nil), value(Num("7", 7)), value(Word("x")));
print(position(Spawn(1, 4)), position(Despawn(2)), Spawn(3, 0).id);
print(total([Num("1", 10), Word("abc")]));

// expect-output: word hi	number 2	nothing	7	-1
// expect-output: 4	-1	3
// expect-output: 19
