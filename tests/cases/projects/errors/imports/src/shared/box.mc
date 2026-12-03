pub fn shown() {}

fn hidden() {}

pub class Box(let secret: Int, pub let size: Int);

impl Box {
    fn peek(self) -> Int {
        self.secret
    }

    pub fn make() -> Box {
        Box(1, 2)
    }
}
