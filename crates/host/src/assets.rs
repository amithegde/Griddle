//! The built web app, read into memory at startup. Requests only look names up,
//! so no request path ever reaches the file system.
use std::{collections::HashMap, fs, io, path::Path, sync::Arc};

use axum::{
    body::Bytes,
    http::{Method, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};

use crate::{Failure, access::is_api};

const INDEX: &str = "/index.html";

#[derive(Clone, Default)]
pub struct Assets(Arc<HashMap<String, Bytes>>);

impl Assets {
    /// Loads a web build. Symbolic links are skipped.
    pub fn load(directory: &Path) -> io::Result<Self> {
        let mut files = HashMap::new();
        read_into(&mut files, directory, "")?;
        if !files.contains_key(INDEX) {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "The web directory has no index.html",
            ));
        }
        Ok(Self(Arc::new(files)))
    }

    pub(crate) fn respond(&self, method: &Method, uri: &Uri) -> Response {
        let path = uri.path();
        if is_api(path) {
            return Failure::missing("Route not found").into_response();
        }
        if method != Method::GET && method != Method::HEAD {
            return Failure::method_not_allowed().into_response();
        }
        // A name without an extension is a view of the single-page app.
        let route = !path
            .rsplit('/')
            .next()
            .is_some_and(|name| name.contains('.'));
        let found = self
            .0
            .get_key_value(path)
            .or_else(|| route.then(|| self.0.get_key_value(INDEX)).flatten());
        match found {
            Some((name, body)) => (
                StatusCode::OK,
                [(header::CONTENT_TYPE, content_type(name))],
                body.clone(),
            )
                .into_response(),
            None => Failure::missing("File not found").into_response(),
        }
    }
}

fn read_into(files: &mut HashMap<String, Bytes>, directory: &Path, prefix: &str) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let name = format!("{prefix}/{name}");
        if kind.is_dir() {
            read_into(files, &entry.path(), &name)?;
        } else if kind.is_file() {
            files.insert(name, fs::read(entry.path())?.into());
        }
    }
    Ok(())
}

fn content_type(name: &str) -> &'static str {
    match name.rsplit('.').next() {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("json") => "application/json",
        Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}
