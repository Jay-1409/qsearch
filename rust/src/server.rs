use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use anyhow::{Context, Result};
use axum::{
    Json, Router,
    body::Body,
    extract::{Path as RoutePath, RawQuery, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use cap_std::fs::Dir;
use rusqlite::{Connection, OptionalExtension};
use serde_json::json;
use tokio::{net::TcpListener, sync::Semaphore, task::spawn_blocking};
use tokio_util::io::ReaderStream;

use crate::{
    catalog::{self, Page},
    pictures,
    scan::{Progress, Status},
    ui,
};

const MAX_SAFE_ID: i64 = 9_007_199_254_740_991;
const INVALID_SEARCH: &str = "Enter a search of up to 160 characters with a valid page cursor.";

#[derive(Clone)]
struct App {
    folder: Arc<str>,
    root: Arc<Path>,
    dir: Arc<Dir>,
    db: Arc<Mutex<Connection>>,
    status: Status,
    previews: Arc<Semaphore>,
}

pub async fn serve(
    listener: TcpListener,
    db: Connection,
    root: PathBuf,
    dir: Arc<Dir>,
    status: Status,
) -> std::io::Result<()> {
    let port = listener.local_addr()?.port();
    let localhost = format!("localhost:{port}");
    let address = format!("127.0.0.1:{port}");
    let folder = root
        .file_name()
        .unwrap_or(root.as_os_str())
        .to_string_lossy();
    let app = App {
        folder: Arc::from(folder.as_ref()),
        root: Arc::from(root),
        dir,
        db: Arc::new(Mutex::new(db)),
        status,
        previews: Arc::new(Semaphore::new(4)),
    };
    let router = Router::new()
        .route("/", get(document))
        .route("/app.js", get(|| async {
            ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
             include_str!("../assets/app.js"))
        }))
        .route("/style.css", get(|| async {
            ([(header::CONTENT_TYPE, "text/css; charset=utf-8")],
             include_str!("../assets/style.css"))
        }))
        .route("/api/status", get(status_json))
        .route("/api/search", get(search_json))
        .route("/fragments/status", get(status_html))
        .route("/fragments/search", get(results_html))
        .route("/image/{id}", get(image))
        .fallback(|| async { (StatusCode::NOT_FOUND, "Image not found.") })
        .with_state(app)
        .layer(middleware::from_fn(move |request: Request, next: Next| {
            let allowed_host = request.headers().get(header::HOST).is_some_and(|host| {
                host == address.as_str() || host == localhost.as_str()
            });
            async move {
                let mut response = if !allowed_host {
                    (StatusCode::FORBIDDEN, "Open QSearch from its local address.").into_response()
                } else if request.method() != Method::GET {
                    (StatusCode::METHOD_NOT_ALLOWED, "Method not allowed.").into_response()
                } else {
                    next.run(request).await
                };
                response.headers_mut().insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
                response.headers_mut().insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(
                    "default-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'",
                ));
                response
            }
        }));
    axum::serve(listener, router).await
}

fn uncached(data: impl IntoResponse) -> Response {
    ([(header::CACHE_CONTROL, "no-store")], data).into_response()
}

fn internal_error(error: impl std::fmt::Display) -> Response {
    eprintln!("{error}");
    uncached((
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({ "error": "QSearch could not complete this request." })),
    ))
}

fn progress(app: &App) -> Progress {
    app.status.lock().unwrap().clone()
}

async fn status_json(State(app): State<App>) -> Response {
    #[derive(serde::Serialize)]
    struct StatusData<'a> {
        folder: &'a str,
        #[serde(flatten)]
        progress: Progress,
    }
    uncached(Json(StatusData {
        folder: &app.folder,
        progress: progress(&app),
    }))
}

async fn status_html(State(app): State<App>) -> Response {
    uncached(Html(ui::status(&app.folder, &progress(&app)).into_string()))
}

fn parse_search(raw: Option<String>) -> (String, Option<i64>) {
    let raw = raw.unwrap_or_default();
    let get = |key| {
        form_urlencoded::parse(raw.as_bytes())
            .find_map(|(name, value)| (name == key).then_some(value))
    };
    let query = get("q").unwrap_or_default().into_owned();
    let before = get("before")
        .map_or(Some(MAX_SAFE_ID), |value| value.trim().parse::<i64>().ok())
        .filter(|id| (1..=MAX_SAFE_ID).contains(id) && query.encode_utf16().count() <= 160);
    (query, before)
}

async fn find(app: &App, query: String, before: i64) -> Result<Page> {
    let db = app.db.clone();
    Ok(spawn_blocking(move || catalog::search(&db.lock().unwrap(), &query, before)).await??)
}

async fn search_json(State(app): State<App>, RawQuery(raw): RawQuery) -> Response {
    let (query, before) = parse_search(raw);
    let Some(before) = before else {
        return uncached((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": INVALID_SEARCH })),
        ));
    };
    match find(&app, query, before).await {
        Ok(page) => uncached(Json(page)),
        Err(error) => internal_error(error),
    }
}

async fn document(State(app): State<App>, RawQuery(raw): RawQuery) -> Response {
    search_html(app, raw, true).await
}

async fn results_html(State(app): State<App>, RawQuery(raw): RawQuery) -> Response {
    search_html(app, raw, false).await
}

async fn search_html(app: App, raw: Option<String>, document: bool) -> Response {
    let (query, before) = parse_search(raw);
    let (page, error, status) = match before {
        Some(before) if !query.is_empty() => match find(&app, query.clone(), before).await {
            Ok(page) => (Some(page), None, StatusCode::OK),
            Err(error) => {
                eprintln!("{error:#}");
                (
                    None,
                    Some("Search failed."),
                    StatusCode::INTERNAL_SERVER_ERROR,
                )
            }
        },
        Some(_) => (None, None, StatusCode::OK),
        None => (None, Some(INVALID_SEARCH), StatusCode::BAD_REQUEST),
    };
    let progress = progress(&app);
    let html = if document {
        ui::document(&app.folder, &progress, &query, page.as_ref(), error)
    } else {
        ui::results(&query, page.as_ref(), &progress, error)
    };
    uncached((status, Html(html.into_string())))
}

async fn image(
    State(app): State<App>,
    RoutePath(id): RoutePath<String>,
    RawQuery(raw): RawQuery,
    headers: HeaderMap,
) -> Response {
    let not_found = |message| (StatusCode::NOT_FOUND, message).into_response();
    let valid_id = !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit());
    let Some(id) = id
        .parse::<i64>()
        .ok()
        .filter(|id| valid_id && *id <= MAX_SAFE_ID)
    else {
        return not_found("Image not found.");
    };
    let db = app.db.clone();
    let record = spawn_blocking(move || {
        db.lock()
            .unwrap()
            .query_row(
                "SELECT path, stamp FROM images WHERE id = ? AND error IS NULL",
                [id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()
    })
    .await;
    let (path, stamp) = match record {
        Ok(Ok(Some(record))) => record,
        Ok(Ok(None)) => return not_found("Image not found."),
        Ok(Err(error)) => return internal_error(error),
        Err(error) => return internal_error(error),
    };
    let Some(media_type) = pictures::media_type(Path::new(&path)) else {
        return not_found("Image not found.");
    };
    let original = form_urlencoded::parse(raw.as_deref().unwrap_or_default().as_bytes())
        .find(|(key, _)| key == "original")
        .is_some_and(|(_, value)| value == "1");
    let etag = format!(
        "\"{stamp}-{}\"",
        if original { "original" } else { "preview" }
    );
    let unchanged = headers
        .get(header::IF_NONE_MATCH)
        .is_some_and(|value| value == etag.as_str());
    let permit = if original || unchanged {
        None
    } else {
        Some(
            app.previews
                .clone()
                .acquire_owned()
                .await
                .expect("preview semaphore stays open"),
        )
    };
    match spawn_blocking(move || -> Result<Option<Response>> {
        let _permit = permit;
        let file = match pictures::open_image(&app.dir, &app.root, Path::new(&path)) {
            Ok(file) => file,
            Err(error) if pictures::missing(&error) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        if pictures::stamp_file(&file)?.as_deref() != Some(&stamp) {
            return Ok(None);
        }
        let cache = [
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, no-cache"),
            ),
            (
                header::ETAG,
                HeaderValue::from_str(&etag).context("Invalid image stamp")?,
            ),
        ];
        if unchanged {
            return Ok(Some((StatusCode::NOT_MODIFIED, cache).into_response()));
        }
        let (mime, body) = if original {
            let stream = ReaderStream::new(tokio::fs::File::from_std(file));
            (media_type, Body::from_stream(stream))
        } else {
            let bytes = pictures::preview(&file, Path::new(&path))?;
            ("image/jpeg", Body::from(bytes))
        };
        Ok(Some(
            (cache, [(header::CONTENT_TYPE, mime)], body).into_response(),
        ))
    })
    .await
    {
        Ok(Ok(Some(response))) => response,
        Ok(Ok(None)) => not_found("Image has changed. Run a new scan."),
        Ok(Err(error)) => internal_error(error),
        Err(error) => internal_error(error),
    }
}
