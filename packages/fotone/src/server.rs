use crate::{
    config::{Config, Headers, LanguageRedirect},
    files::{Asset, Content, Encoding, Files, Lookup, get_encodings, mime_type},
    routing::{Rule, decode_path, encode_path, public_path, redirect_target, select_language},
};
use bytes::Bytes;
use futures_util::TryStreamExt;
use http_body_util::{BodyExt, Full, StreamBody, combinators::UnsyncBoxBody};
use hyper::{
    Method, Request, Response, StatusCode, Version,
    body::{Body, Frame, Incoming, SizeHint},
    header::{self, HeaderMap, HeaderName, HeaderValue},
};
use std::{
    borrow::Cow,
    cell::LazyCell,
    convert::Infallible,
    io,
    net::IpAddr,
    path::Path,
    pin::Pin,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, Ordering},
    },
    task::{Context, Poll},
    time::Instant,
};
use tokio::io::AsyncReadExt;
use tokio_util::io::ReaderStream;

const METHODS: &str = "GET, HEAD";
const CORS_METHODS: &str = "GET, HEAD, OPTIONS";
static TAGS: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r#"(?:W/)?"[^"]*""#).expect("literal regex"));

pub struct State {
    pub config: Config,
    pub ready: AtomicBool,
    files: Arc<Files>,
}

impl State {
    pub fn new(config: Config) -> io::Result<Self> {
        let files = Arc::new(Files::new(&config.directory)?);
        Ok(Self {
            config,
            files,
            ready: AtomicBool::new(true),
        })
    }

    pub async fn serve(
        &self,
        request: Request<Incoming>,
        peer: IpAddr,
    ) -> Result<Response<ResponseBody>, Infallible> {
        let log = (!self.config.quiet).then(|| RequestLog {
            started: Instant::now(),
            address: self.config.client_address(peer, request.headers()),
            method: request.method().clone(),
            path: request.uri().path().to_owned(),
            status: StatusCode::INTERNAL_SERVER_ERROR,
        });

        let mut response = match self.route(&request).await {
            Ok(response) => response,
            Err(error) => {
                if !self.config.quiet {
                    eprintln!("{error}");
                }

                let path = decode_path(request.uri().path());
                let reply = Reply::new(self, &request, path.as_deref().unwrap_or("/"));
                reply.text(StatusCode::INTERNAL_SERVER_ERROR, "Internal server error.")
            }
        };

        if let Some(mut log) = log {
            log.status = response.status();
            response.body_mut().log = Some(log);
        }

        Ok(response)
    }

    async fn route(&self, request: &Request<Incoming>) -> io::Result<Response<ResponseBody>> {
        let path = decode_path(request.uri().path());
        let reply = Reply::new(self, request, path.as_deref().unwrap_or("/"));
        let valid_query = request
            .uri()
            .query()
            .is_none_or(|query| !query.contains(|c: char| c.is_control() || c == '#'));

        let Some(decoded) = path.filter(|_| valid_query) else {
            return Ok(reply.text(StatusCode::BAD_REQUEST, "Bad request."));
        };

        if request.version() == Version::HTTP_11 && !request.headers().contains_key(header::HOST) {
            return Ok(reply.text(StatusCode::BAD_REQUEST, "Bad request."));
        }

        let method = request.method();
        if *method == Method::OPTIONS && self.config.cors {
            return Ok(reply.preflight());
        }

        let path = if self.config.strip_trailing_slash && decoded.len() > 1 {
            decoded.strip_suffix('/').unwrap_or(&decoded)
        } else {
            &decoded
        };

        if let Some(auth) = &self.config.auth
            && !auth
                .allows(path, request.headers().get(header::AUTHORIZATION))
                .await
        {
            let response = reply.single_header(
                StatusCode::UNAUTHORIZED,
                header::WWW_AUTHENTICATE,
                HeaderValue::from_static("Basic realm=\"fotone\""),
            );
            return Ok(response);
        }

        if *method != Method::GET && *method != Method::HEAD {
            let allow = if self.config.cors {
                CORS_METHODS
            } else {
                METHODS
            };
            return Ok(reply.single_header(
                StatusCode::METHOD_NOT_ALLOWED,
                header::ALLOW,
                HeaderValue::from_static(allow),
            ));
        }

        if path == "/health" {
            let ready = self.ready.load(Ordering::Relaxed);
            let (status, payload) = if ready {
                (
                    StatusCode::OK,
                    br#"{"code":"OK","message":"Ready."}"#.as_slice(),
                )
            } else {
                (
                    StatusCode::SERVICE_UNAVAILABLE,
                    br#"{"code":"UNAVAILABLE","message":"Unavailable."}"#.as_slice(),
                )
            };

            return Ok(reply.json(status, Bytes::from_static(payload)));
        }

        if path == "/env"
            && let Some(payload) = &self.config.public_env
        {
            return Ok(reply.json(StatusCode::OK, payload.clone()));
        }

        if let Some((rule, destination)) = reply.resolve_redirect(path)
            && redirect_target(&destination)
        {
            let status = StatusCode::from_u16(rule.status).expect("validated status");
            if rule.negotiate {
                return Ok(reply.language_redirect(status, destination));
            }
            return Ok(reply.redirect(status, destination));
        }

        if path == "/"
            && let Some(redirect) = &self.config.language_redirect
        {
            let target = reply
                .language(redirect)
                .map_or(&redirect.default, |(_, path)| path);
            return Ok(reply.language_redirect(StatusCode::FOUND, target.clone()));
        }

        if decoded != path {
            return Ok(reply.canonical_redirect(path));
        }

        let relative = if self.config.base_path == "/" {
            Some(path)
        } else if path == self.config.base_path {
            Some("/")
        } else {
            path.strip_prefix(self.config.base_path.as_str())
                .filter(|suffix| suffix.starts_with('/'))
        };

        reply.static_file(path, relative).await
    }
}

struct RequestLog {
    started: Instant,
    address: IpAddr,
    method: Method,
    path: String,
    status: StatusCode,
}

pub struct ResponseBody {
    body: UnsyncBoxBody<Bytes, io::Error>,
    log: Option<RequestLog>,
}

impl ResponseBody {
    fn full(bytes: Bytes) -> Self {
        let body = Full::new(bytes)
            .map_err(|never| match never {})
            .boxed_unsync();
        Self { body, log: None }
    }

    fn stream(file: std::fs::File, size: u64) -> Self {
        let file = tokio::fs::File::from_std(file).take(size);
        let frames = ReaderStream::with_capacity(file, 64 * 1024).map_ok(Frame::data);
        let body = StreamBody::new(frames).boxed_unsync();
        Self { body, log: None }
    }
}

impl Body for ResponseBody {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, io::Error>>> {
        Pin::new(&mut self.body).poll_frame(context)
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

impl Drop for ResponseBody {
    fn drop(&mut self) {
        if let Some(log) = self.log.take() {
            let stamp = chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, false);
            let path = log.path.replace(char::is_control, "");
            let elapsed = log.started.elapsed().as_secs_f64() * 1_000.0;
            println!(
                "{stamp} {} {} {path} {} {elapsed:.1}ms",
                log.address,
                log.method,
                log.status.as_u16()
            );
        }
    }
}

struct Reply<'a> {
    state: &'a State,
    request: &'a Request<Incoming>,
    headers: Option<HeaderMap<Option<HeaderValue>>>,
}

impl<'a> Reply<'a> {
    fn new(state: &'a State, request: &'a Request<Incoming>, path: &str) -> Self {
        let config = &state.config;
        let mut headers = None;

        let mut add = |values: &Headers| {
            let headers = headers.get_or_insert_with(HeaderMap::<Option<HeaderValue>>::default);

            for (name, value) in values {
                headers.insert(name, value.clone());
            }
        };

        if !config.headers.is_empty() {
            add(&config.headers);
        }

        for (patterns, values) in &config.header_rules {
            if patterns.iter().any(|pattern| pattern.matches(path)) {
                add(values);
            }
        }

        Self {
            state,
            request,
            headers,
        }
    }

    fn apply_headers(&self, target: &mut HeaderMap) {
        if let Some(headers) = &self.headers {
            for (name, value) in headers {
                if let Some(value) = value {
                    target.insert(name, value.clone());
                } else {
                    target.remove(name);
                }
            }
        }
    }

    fn response(
        &self,
        status: StatusCode,
        headers: HeaderMap,
        body: ResponseBody,
    ) -> Response<ResponseBody> {
        let mut response = Response::new(body);
        *response.status_mut() = status;
        *response.headers_mut() = headers;
        response
    }

    fn simple(
        &self,
        status: StatusCode,
        mut headers: HeaderMap,
        body: Option<Bytes>,
    ) -> Response<ResponseBody> {
        self.apply_headers(&mut headers);

        if let Some(bytes) = &body {
            headers.insert(header::CONTENT_LENGTH, HeaderValue::from(bytes.len()));
        }

        let bytes = if self.request.method() == Method::HEAD {
            Bytes::new()
        } else {
            body.unwrap_or_default()
        };
        self.response(status, headers, ResponseBody::full(bytes))
    }

    fn single_header(
        &self,
        status: StatusCode,
        name: HeaderName,
        value: HeaderValue,
    ) -> Response<ResponseBody> {
        let mut headers = HeaderMap::new();
        headers.insert(name, value);
        self.simple(status, headers, None)
    }

    fn text(&self, status: StatusCode, text: &'static str) -> Response<ResponseBody> {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/plain; charset=utf-8"),
        );
        self.simple(status, headers, Some(Bytes::from_static(text.as_bytes())))
    }

    fn json(&self, status: StatusCode, bytes: Bytes) -> Response<ResponseBody> {
        let size = bytes.len();
        let mut response = self.simple(status, HeaderMap::new(), Some(bytes));
        let headers = response.headers_mut();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json; charset=utf-8"),
        );
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        headers.insert(header::CONTENT_LENGTH, HeaderValue::from(size));
        response
    }

    fn redirect(&self, status: StatusCode, destination: String) -> Response<ResponseBody> {
        match HeaderValue::from_str(&destination) {
            Ok(location) => self.single_header(status, header::LOCATION, location),
            Err(_) => self.text(StatusCode::INTERNAL_SERVER_ERROR, "Internal server error."),
        }
    }

    fn resolve_redirect(&self, path: &str) -> Option<(&Rule, String)> {
        let config = &self.state.config;
        let language = LazyCell::new(|| {
            let redirect = config.language_redirect.as_ref()?;
            let tag = self
                .language(redirect)
                .map(|(tag, _)| tag.as_str())
                .or(config.default_language.as_deref())?;
            Some((tag, &redirect.languages))
        });
        let resolve = |path: &str| {
            config
                .redirects
                .iter()
                .enumerate()
                .find_map(|(index, rule)| {
                    rule.apply(path, || *language).map(|target| (index, target))
                })
        };
        let (index, destination) = resolve(path)?;
        let rule = &config.redirects[index];
        if rule.negotiate {
            let mut target = Cow::Borrowed(destination.as_str());
            let mut visited = vec![index];
            while let Some(decoded) = decode_path(target.split(['?', '#']).next()?) {
                let path = if config.strip_trailing_slash && decoded.len() > 1 {
                    decoded.trim_end_matches('/')
                } else {
                    &decoded
                };
                let Some((matched, next)) = resolve(path) else {
                    break;
                };
                if visited.contains(&matched) {
                    return None;
                }
                visited.push(matched);
                target = Cow::Owned(next);
            }
        }
        Some((rule, destination))
    }

    fn language<'b>(&self, redirect: &'b LanguageRedirect) -> Option<(&'b String, &'b String)> {
        let preferences = self
            .request
            .headers()
            .get_all(header::ACCEPT_LANGUAGE)
            .iter()
            .filter_map(|value| value.to_str().ok());
        select_language(preferences, &redirect.languages)
    }

    fn language_redirect(&self, status: StatusCode, destination: String) -> Response<ResponseBody> {
        let mut response = self.redirect(status, self.with_query(destination));
        let headers = response.headers_mut();
        extend_vary(headers, "Accept-Language");
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        response
    }

    fn with_query(&self, mut destination: String) -> String {
        if let Some(query) = self.request.uri().query() {
            let end = destination.find('#').unwrap_or(destination.len());
            let separator = if destination[..end].contains('?') {
                '&'
            } else {
                '?'
            };
            destination.insert(end, separator);
            destination.insert_str(end + 1, query);
        }

        destination
    }

    fn canonical_redirect(&self, path: &str) -> Response<ResponseBody> {
        self.redirect(
            StatusCode::MOVED_PERMANENTLY,
            self.with_query(encode_path(path)),
        )
    }

    fn preflight(&self) -> Response<ResponseBody> {
        let headers = self.request.headers();

        if headers
            .get(header::ACCESS_CONTROL_REQUEST_METHOD)
            .is_some_and(|value| !matches!(value.as_bytes(), b"GET" | b"HEAD" | b"OPTIONS"))
        {
            return self.single_header(
                StatusCode::METHOD_NOT_ALLOWED,
                header::ALLOW,
                HeaderValue::from_static(CORS_METHODS),
            );
        }

        let mut response_headers = HeaderMap::new();
        response_headers.insert(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static(CORS_METHODS),
        );

        if let Some(value) = headers.get(header::ACCESS_CONTROL_REQUEST_HEADERS) {
            response_headers.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, value.clone());
        }

        self.simple(StatusCode::NO_CONTENT, response_headers, None)
    }

    async fn static_file(
        &self,
        path: &str,
        relative: Option<&str>,
    ) -> io::Result<Response<ResponseBody>> {
        let config = &self.state.config;
        let files = &self.state.files;
        let encoding = self
            .request
            .headers()
            .get(header::ACCEPT_ENCODING)
            .and_then(|value| value.to_str().ok());
        let mut variants = get_encodings(encoding);
        let range = if self.request.method() == Method::GET {
            ByteRange::parse(self.request.headers())
        } else {
            None
        };

        if let Some(relative) = relative.filter(|value| public_path(value)) {
            if range.is_some()
                && let Some(index) = variants
                    .iter()
                    .position(|&(encoding, rank)| encoding == Encoding::Identity && rank > 0)
            {
                variants[..=index].rotate_right(1);
            }
            let rewrite = config
                .rewrites
                .iter()
                .find_map(|rule| rule.apply(path, || None));

            if config.clean_urls
                && relative.ends_with(".html")
                && !matches!(files.lookup(relative, variants).await?, Lookup::Missing)
            {
                return Ok(self.canonical_redirect(&path[..path.len() - ".html".len()]));
            }

            let target = match &rewrite {
                Some(path) => decode_path(path),
                None => Some(std::borrow::Cow::Borrowed(relative)),
            };

            let mut asset = Lookup::Missing;

            if let Some(target) = target {
                asset = files.lookup(&target, variants).await?;

                if matches!(asset, Lookup::Missing)
                    && rewrite.is_none()
                    && config.extension_fallback
                    && target != "/"
                    && Path::new(target.as_ref()).extension().is_none()
                {
                    asset = files.lookup(&format!("{target}.html"), variants).await?;
                }
            }

            if matches!(asset, Lookup::Missing) && rewrite.is_none() {
                let directory = relative.trim_end_matches('/');
                asset = files
                    .lookup(&format!("{directory}/index.html"), variants)
                    .await?;
            }

            if let Some(spa) = &config.spa
                && matches!(asset, Lookup::Missing)
                && rewrite.is_none()
                && Path::new(relative).extension().is_none()
                && !config
                    .spa_excludes
                    .iter()
                    .any(|pattern| pattern.matches(path))
            {
                asset = files.lookup(spa, variants).await?;
            }

            match asset {
                Lookup::Unacceptable => {
                    let mut headers = HeaderMap::new();
                    headers.insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
                    headers.insert(
                        header::CONTENT_TYPE,
                        HeaderValue::from_static("text/plain; charset=utf-8"),
                    );
                    return Ok(self.simple(
                        StatusCode::NOT_ACCEPTABLE,
                        headers,
                        Some(Bytes::from_static(b"Not acceptable.")),
                    ));
                }
                Lookup::Found(asset) => {
                    if let Some(response) = self.asset(asset, StatusCode::OK, range).await? {
                        return Ok(response);
                    }
                }
                Lookup::Missing => {}
            }
        }

        if let Lookup::Found(asset) = files.lookup("/404.html", get_encodings(encoding)).await?
            && let Some(response) = self.asset(asset, StatusCode::NOT_FOUND, None).await?
        {
            return Ok(response);
        }

        Ok(self.text(StatusCode::NOT_FOUND, "Not found."))
    }

    async fn asset(
        &self,
        asset: Asset,
        mut status: StatusCode,
        range: Option<ByteRange>,
    ) -> io::Result<Option<Response<ResponseBody>>> {
        let mut headers = HeaderMap::with_capacity(9);
        headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
        headers.insert(
            header::CACHE_CONTROL,
            self.state.config.cache_control.clone(),
        );
        let (modified, tag) = asset.validators();
        headers.insert(header::LAST_MODIFIED, modified);
        headers.insert(header::ETAG, tag);
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static(mime_type(&asset.path)),
        );
        self.apply_headers(&mut headers);
        extend_vary(&mut headers, "Accept-Encoding");

        if status == StatusCode::OK && is_fresh(self.request.headers(), &headers) {
            headers.remove(header::CONTENT_TYPE);
            return Ok(Some(self.response(
                StatusCode::NOT_MODIFIED,
                headers,
                ResponseBody::full(Bytes::new()),
            )));
        }

        let size = asset.size();
        let selection = if let Some(range) =
            range.filter(|_| if_range_matches(self.request.headers(), &headers))
        {
            let Some((start, end)) = range.resolve(size) else {
                headers.insert(
                    header::CONTENT_RANGE,
                    format!("bytes */{size}")
                        .parse()
                        .expect("numeric Content-Range"),
                );
                headers.insert(header::CONTENT_LENGTH, HeaderValue::from_static("0"));
                return Ok(Some(self.response(
                    StatusCode::RANGE_NOT_SATISFIABLE,
                    headers,
                    ResponseBody::full(Bytes::new()),
                )));
            };
            headers.insert(
                header::CONTENT_RANGE,
                format!("bytes {start}-{end}/{size}")
                    .parse()
                    .expect("numeric Content-Range"),
            );
            status = StatusCode::PARTIAL_CONTENT;
            Some((start, end - start + 1))
        } else {
            None
        };
        let length = selection.map_or(size, |(_, length)| length);
        headers.insert(header::CONTENT_LENGTH, HeaderValue::from(length));

        if asset.encoding.name() != "identity" {
            headers.insert(
                header::CONTENT_ENCODING,
                HeaderValue::from_static(asset.encoding.name()),
            );
        }

        let mut body = ResponseBody::full(Bytes::new());

        if self.request.method() != Method::HEAD {
            let content = match selection {
                Some((start, length)) => {
                    self.state.files.range_content(asset, start, length).await?
                }
                None => self.state.files.content(asset).await?,
            };
            match content {
                Some(Content::Buffered(bytes)) => body = ResponseBody::full(bytes),
                Some(Content::Stream(file)) => body = ResponseBody::stream(file, length),
                None => return Ok(None),
            }
        }

        Ok(Some(self.response(status, headers, body)))
    }
}

enum ByteRange {
    From(u64, u64),
    Suffix(u64),
}

impl ByteRange {
    fn parse(headers: &HeaderMap) -> Option<Self> {
        let mut fields = headers.get_all(header::RANGE).iter();
        let (unit, value) = fields.next()?.to_str().ok()?.split_once('=')?;
        if fields.next().is_some() || !unit.eq_ignore_ascii_case("bytes") {
            return None;
        }
        let (first, last) = value.split_once('-')?;
        if !first
            .bytes()
            .chain(last.bytes())
            .all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let number = |digits: &str| {
            digits.trim_start_matches('0').bytes().fold(0u64, |n, b| {
                n.saturating_mul(10).saturating_add(u64::from(b - b'0'))
            })
        };
        if first.is_empty() {
            return (!last.is_empty()).then(|| Self::Suffix(number(last)));
        }
        if last.is_empty() {
            return Some(Self::From(number(first), u64::MAX));
        }
        let first = first.trim_start_matches('0');
        let last = last.trim_start_matches('0');
        ((first.len(), first) <= (last.len(), last))
            .then(|| Self::From(number(first), number(last)))
    }

    fn resolve(self, size: u64) -> Option<(u64, u64)> {
        let last = size.checked_sub(1)?;
        match self {
            Self::From(start, end) if start < size => Some((start, end.min(last))),
            Self::Suffix(length) if length > 0 => Some((size.saturating_sub(length), last)),
            _ => None,
        }
    }
}

fn if_range_matches(request: &HeaderMap, response: &HeaderMap) -> bool {
    let mut fields = request.get_all(header::IF_RANGE).iter();
    let Some(value) = fields.next() else {
        return true;
    };
    if fields.next().is_some() {
        return false;
    }
    if value.as_bytes().starts_with(b"\"") {
        return response.get(header::ETAG) == Some(value)
            && value.as_bytes().ends_with(b"\"")
            && value.as_bytes().len() >= 2
            && value.as_bytes()[1..value.as_bytes().len() - 1]
                .iter()
                .all(|&b| b == 0x21 || (0x23..=0x7e).contains(&b) || b >= 0x80);
    }
    let date = |value: &HeaderValue| httpdate::parse_http_date(value.to_str().ok()?).ok();
    date(value)
        .zip(response.get(header::LAST_MODIFIED).and_then(date))
        .is_some_and(|(validator, modified)| validator == modified)
}

fn extend_vary(headers: &mut HeaderMap, name: &'static str) {
    let vary = headers
        .get(header::VARY)
        .and_then(|value| value.to_str().ok())
        .filter(|value| !value.is_empty());
    if let Some(vary) = vary {
        if vary
            .split(',')
            .any(|value| value.trim() == "*" || value.trim().eq_ignore_ascii_case(name))
        {
            return;
        }

        if let Ok(value) = HeaderValue::from_str(&format!("{vary}, {name}")) {
            headers.insert(header::VARY, value);
        }
    } else {
        headers.insert(header::VARY, HeaderValue::from_static(name));
    }
}

fn weak_tag(value: &str) -> &str {
    value.strip_prefix("W/").unwrap_or(value)
}

fn is_fresh(request: &HeaderMap, response: &HeaderMap) -> bool {
    if request.contains_key(header::IF_NONE_MATCH) {
        let values = request.get_all(header::IF_NONE_MATCH);
        let mut candidates = values
            .iter()
            .filter_map(|value| value.to_str().ok())
            .peekable();

        if candidates
            .peek()
            .is_some_and(|candidate| candidate.trim() == "*")
            && values.iter().count() == 1
        {
            return true;
        }

        let Some(current) = response
            .get(header::ETAG)
            .and_then(|value| value.to_str().ok())
        else {
            return false;
        };

        return candidates.any(|list| {
            TAGS.find_iter(list)
                .any(|tag| weak_tag(tag.as_str()) == weak_tag(current))
        });
    }

    let date = |headers: &HeaderMap, name| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| httpdate::parse_http_date(value).ok())
    };

    date(request, header::IF_MODIFIED_SINCE)
        .zip(date(response, header::LAST_MODIFIED))
        .is_some_and(|(since, modified)| modified <= since)
}
