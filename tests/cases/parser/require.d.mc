// A user declaration file for a package: the file attribute, then imports and declarations.
@require("ReplicatedStorage.Packages.Promise")

import shared.util.Thing;

@luau_name("PromiseLike")
extern class Promise<T> {
    fn andThen<U>(callback: fn(T) -> U) -> Promise<U>;
}
