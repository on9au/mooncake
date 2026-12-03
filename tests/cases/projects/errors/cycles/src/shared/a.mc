// `a` and `b` import each other, and `c` imports itself.
import shared.b.fromB;

pub fn fromA() -> Int {
    fromB()
}
