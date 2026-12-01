// `let` fields of stable receivers are smart-cast like locals; `let mut` fields are copied into
// a local first.

class Node(pub let value: Int, pub let next: Node?) {
    pub let mut note: String? = nil;
}

impl Node {
    fn sum(self) -> Int {
        if self.next == nil {
            return self.value;
        }
        self.value + self.next.sum()
    }

    fn noteLength(self) -> Int {
        let note = self.note;
        if note != nil { note.len() } else { 0 }
    }
}

fn second(n: Node) -> Int {
    if n.next != nil { n.next.value } else { -1 }
}

fn firstNote(n: Node?) -> String {
    n?.note ?: "none"
}

let list = Node(1, Node(2, Node(3, nil)));
list.note = "head";
print(list.sum(), second(list), list.noteLength(), firstNote(list), firstNote(list.next), firstNote(nil));

// expect-output: 6	2	4	head	none	none
