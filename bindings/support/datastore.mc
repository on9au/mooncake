// `mooncake.datastore`: the errors of DataStore requests (DESIGN.md §3.9). Built into the compiler,
// and written next to the output only when a file uses it.

/// Why a DataStore request failed. Roblox starts the message with a code; each case covers a range
/// of codes that call for the same reaction.
pub sealed class DataStoreError;

/// The request itself is invalid, such as an empty key or a value that can't be stored (codes 100
/// to 199). Retrying won't help.
pub class Invalid(pub let code: Int, pub let message: String) : DataStoreError();

/// Too many requests are queued (codes 300 to 399). Wait, then retry.
pub class Throttled(pub let code: Int, pub let message: String) : DataStoreError();

/// The service couldn't handle the request, for example while the experience shuts down, or it
/// failed on Roblox's side (codes 400 to 599). Retry later.
pub class Unavailable(pub let code: Int, pub let message: String) : DataStoreError();

/// Any other failure, with its code when the message starts with one.
pub class Other(pub let code: Int?, pub let message: String) : DataStoreError();

impl DataStoreError {
    /// The error a failure message describes: `"301: GetAsync request dropped. …"`.
    pub fn fromMessage(message: String) -> DataStoreError {
        let code = if message.sub(3, 4) == ":" { message.sub(0, 3).toInt() } else { nil };
        if code == nil {
            return Other(nil, message);
        }
        if code >= 100 && code < 200 {
            return Invalid(code, message);
        }
        if code >= 300 && code < 400 {
            return Throttled(code, message);
        }
        if code >= 400 && code < 600 {
            return Unavailable(code, message);
        }
        Other(code, message)
    }
}
