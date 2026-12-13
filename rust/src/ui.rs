use maud::{DOCTYPE, Markup, html};

use crate::{catalog::Page, scan::Progress};

pub fn document(
    folder: &str,
    progress: &Progress,
    query: &str,
    page: Option<&Page>,
    error: Option<&str>,
) -> Markup {
    html! {
        (DOCTYPE)
        html lang="en" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                meta name="color-scheme" content="light";
                title { "QSearch · Search text in images" }
                link rel="stylesheet" href="/style.css";
                script src="/app.js" defer {}
            }
            body {
                header class="top" {
                    div class="shell top-inner" {
                        a class="brand" href="/" {
                            span class="brand-mark" aria-hidden="true" { "Q" }
                            "QSearch"
                        }
                        (pill(progress))
                    }
                }
                main class="shell" {
                    section class="hero" aria-labelledby="title" {
                        div {
                            h1 id="title" { "Find the words" br; "in your images." }
                            p { "Search for text on signs, labels, T-shirts, and more." }
                            form id="search" action="/" role="search" {
                                label class="visually-hidden" for="query" { "Search text in images" }
                                div class="search-field" {
                                    span class="search-icon" aria-hidden="true" {}
                                    input id="query" name="q" type="search"
                                        value=(query) placeholder="Enter your search terms"
                                        maxlength="160" autocomplete="off" required;
                                    button type="submit" { "Search " span aria-hidden="true" { "↗" } }
                                }
                            }
                        }
                        (library(folder, progress))
                    }
                    section class="results" aria-labelledby="results-title" id="results" {
                        (results(query, page, progress, error))
                    }
                }
            }
        }
    }
}

pub fn status(folder: &str, progress: &Progress) -> Markup {
    html! { (pill(progress)) (library(folder, progress)) }
}

fn pill(progress: &Progress) -> Markup {
    let label = match progress.state {
        "complete" => "Scan complete",
        "error" => "Scan stopped",
        _ => "Indexing",
    };
    html! { span class="status" id="state" data-state=(progress.state) role="status" { (label) } }
}

fn library(folder: &str, progress: &Progress) -> Markup {
    html! {
        aside class="library" id="library" aria-labelledby="library-label" {
            h2 id="library-label" { "Image folder" }
            p id="folder" { (folder) }
            dl {
                div { dt { "Indexed this scan" } dd id="indexed" { (progress.indexed) } }
                div { dt { "Already indexed" } dd id="reused" { (progress.reused) } }
                @if progress.failed > 0 {
                    div id="failures" { dt { "Scan issues" } dd id="failed" { (progress.failed) } }
                }
            }
            @if let Some(error) = &progress.error {
                p class="scan-error" id="scan-error" { (error) }
            }
        }
    }
}

pub fn results(
    query: &str,
    page: Option<&Page>,
    progress: &Progress,
    error: Option<&str>,
) -> Markup {
    let count = page.map_or(0, |page| page.results.len());
    let note = if let Some(error) = error {
        error
    } else if page.is_none() {
        "Matching images will appear here when you search."
    } else if progress.state == "indexing" {
        "No matches yet. Indexing is in progress."
    } else {
        "No images match this search."
    };
    html! {
        div class="results-heading" {
            h2 id="results-title" { "Results" }
            span id="shown" aria-live="polite" aria-atomic="true" {
                @if count > 0 { (count) " shown" }
            }
        }
        p class="results-note" id="note" role="status" hidden[count > 0] { (note) }
        ul class="grid" id="cards" {
            @if let Some(page) = page {
                @for item in &page.results {
                    @let image = format!("/image/{}", item.id);
                    li class="card" {
                        a href=(format!("{image}?original=1")) target="_blank" rel="noopener"
                            aria-label=(format!("Open original image: {} (new tab)", item.path)) {
                            div class="preview" {
                                img src=(image) alt="" loading="lazy";
                            }
                            div class="card-body" {
                                h3 { (item.path) }
                                p { (item.excerpt) }
                            }
                        }
                    }
                }
            }
        }
        @if let Some(cursor) = page.and_then(|page| page.next) {
            @let params = form_urlencoded::Serializer::new(String::new())
                .append_pair("q", query).append_pair("before", &cursor.to_string()).finish();
            a class="more" id="more" href=(format!("/?{params}")) { "Load more" }
        }
    }
}
