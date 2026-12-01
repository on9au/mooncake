// `when` must cover every case when it produces a value, and when its subject is a Bool.

fn label(n: Int) -> String {
    when n {
        0 => "zero",
        1 => "one",
    }
}

fn answer(b: Bool) -> String {
    when b {
        true => "yes",
    }
}

fn maybe(b: Bool?) -> String {
    when b {
        true => "yes",
        false => "no",
    }
}

let ready = true;
when ready {
    true => print("go"),
}

let size = when {
    ready => 1,
};
