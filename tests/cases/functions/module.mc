// A module file exports its `pub` functions. Names that are Luau keywords or globals are
// renamed in the output, but keep their names in the export table.

pub fn double(x: Int) -> Int {
    x * 2
}

pub fn end(x: Int) -> Int {
    helper(x) + 1
}

fn helper(x: Int) -> Int {
    let table = x;
    table
}
