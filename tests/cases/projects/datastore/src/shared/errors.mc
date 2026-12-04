// The compiler's error modules are imported like any module, and run as written.

import mooncake.datastore.{DataStoreError, Invalid, Throttled, Unavailable, Other};
import mooncake.http;

pub fn describe(error: DataStoreError) -> String {
    when error {
        is Invalid => "invalid ${error.code}",
        is Throttled => "throttled ${error.code}",
        is Unavailable => "unavailable ${error.code}",
        is Other => "other: ${error.message}",
    }
}

pub fn status(message: String) -> String {
    let error = http.HttpError.fromMessage(message);
    when error {
        is http.Status => "status ${error.code}",
        is http.Disabled => "disabled",
        is http.Other => "other",
    }
}
