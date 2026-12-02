// A declaration file: generic classes, namespaces, operators, and names declared later.

extern class Bag<T> : MutArray<T> {
    fn take() -> T?;
    static fn of<U>(..items: U) -> Bag<U>;
    constructor(capacity: Int = 8);
    operator +(other: Bag<T>) -> Bag<T>;
}

@service extern class Store {
    @yields fn load(key: String) -> Record?;
}

extern class Record {
    let mut value: Number;
}

extern let store: Store;

extern namespace Moods {
    class Mood {
        static let Happy: Mood;
        static let Sad: Mood;
    }
    namespace Inner {
        fn pick() -> Mood;
    }
}
