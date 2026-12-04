// `mooncake.http`: the errors of `HttpService` requests (DESIGN.md §3.9). Built into the compiler,
// and written next to the output only when a file uses it.

/// Why an HTTP request failed.
pub sealed class HttpError;

/// The server answered with an error status, such as 404 or 429.
pub class Status(pub let code: Int, pub let message: String) : HttpError();

/// HTTP requests aren't enabled in the experience's settings.
pub class Disabled(pub let message: String) : HttpError();

/// Any other failure: a timeout, a name that didn't resolve, too many requests from this server,
/// or text that isn't JSON.
pub class Other(pub let code: Int?, pub let message: String) : HttpError();

impl HttpError {
    /// The error a failure message describes: `"HTTP 404 (Not Found)"`.
    pub fn fromMessage(message: String) -> HttpError {
        if message.contains("not enabled") {
            return Disabled(message);
        }
        let at = message.find("HTTP ");
        if at != nil {
            let code = message.sub(at + 5, at + 8).toInt();
            if code != nil {
                return Status(code, message);
            }
        }
        Other(nil, message)
    }
}
