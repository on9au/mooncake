// Results and their error types used from another file.

pub sealed class TakeError;
pub class NotHeld(pub let item: String) : TakeError();
pub class Locked : TakeError();

pub class Bag(let mut items: MutArray<String>, let locked: Bool);

impl Bag {
    pub fn take(self, item: String) -> Result<String, TakeError> {
        if self.locked { return Err(Locked()); }
        let at = self.items.indexOf(item);
        if at == nil { return Err(NotHeld(item)); }
        self.items.removeAt(at);
        Ok(item)
    }
}

pub fn takeBoth(bag: Bag, a: String, b: String) -> Result<String, TakeError> {
    let first = bag.take(a)?;
    let second = bag.take(b)?;
    Ok("${first} and ${second}")
}
