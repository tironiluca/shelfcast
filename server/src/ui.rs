//! The Angular app, compiled into the program so there is one file to install.

use axum::{
    http::{StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "../web/dist/shelfcast/browser"]
struct Assets;

pub async fn serve(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let (name, file) = match Assets::get(path) {
        Some(file) => (path, file),
        // A route of the app, such as /displays. A missing file is a real 404.
        None if !path.rsplit('/').next().unwrap_or_default().contains('.') => {
            match Assets::get("index.html") {
                Some(file) => ("index.html", file),
                None => return (StatusCode::NOT_FOUND, "the UI is not built").into_response(),
            }
        }
        None => return StatusCode::NOT_FOUND.into_response(),
    };
    // Angular puts a hash of the content in the names of the others.
    let cache = match name {
        "index.html" | "favicon.svg" | "third-party-licenses.txt" => "no-cache",
        _ => "public, max-age=31536000, immutable",
    };
    let headers = [
        (header::CONTENT_TYPE, file.metadata.mimetype().to_owned()),
        (header::CACHE_CONTROL, cache.to_owned()),
    ];
    (headers, file.data).into_response()
}
