//! The server of ../main.ayu in Rust, with axum, tokio and serde: the same
//! routes, the same users and the same responses.
//!
//!     cargo build --release && target/release/ayu-bench-server 8080

use std::sync::Arc;

use axum::{
    extract::{
        rejection::{JsonRejection, QueryRejection},
        Path, Query, Request, State,
    },
    http::{header, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Clone)]
struct User {
    id: i64,
    name: String,
    email: String,
    role: String,
    active: bool,
    tags: Vec<String>,
}

#[derive(Serialize)]
struct Page<'a> {
    total: usize,
    offset: usize,
    users: Vec<&'a User>,
}

#[derive(Deserialize)]
struct UserQuery {
    role: Option<String>,
    limit: Option<i64>,
    offset: Option<i64>,
}

#[derive(Deserialize)]
struct Item {
    sku: String,
    quantity: i64,
    unit_price_cents: i64,
}

#[derive(Deserialize)]
struct Order {
    customer_id: i64,
    items: Vec<Item>,
}

#[derive(Serialize)]
struct Line {
    sku: String,
    quantity: i64,
    total_cents: i64,
}

#[derive(Serialize)]
struct Receipt {
    customer_id: i64,
    lines: Vec<Line>,
    subtotal_cents: i64,
    tax_cents: i64,
    total_cents: i64,
}

fn users() -> Vec<User> {
    let roles = ["admin", "member", "viewer"];
    (1..=1000)
        .map(|i| {
            let mut tags = vec![format!("team-{}", i % 7)];
            if i % 5 == 0 {
                tags.push("billing".to_string());
            }
            User {
                id: i,
                name: format!("User {i}"),
                email: format!("user{i}@example.com"),
                role: roles[(i % 3) as usize].to_string(),
                active: i % 4 != 0,
                tags,
            }
        })
        .collect()
}

fn text(status: u16, body: &'static str) -> Response {
    (StatusCode::from_u16(status).unwrap(), body).into_response()
}

fn json<T: Serialize>(status: u16, x: &T) -> Response {
    match serde_json::to_vec(x) {
        Ok(body) => (
            StatusCode::from_u16(status).unwrap(),
            [(header::CONTENT_TYPE, "application/json")],
            body,
        )
            .into_response(),
        Err(_) => text(500, "cannot write\n"),
    }
}

async fn health() -> Response {
    text(200, "ok\n")
}

async fn list(
    State(all): State<Arc<Vec<User>>>,
    query: Result<Query<UserQuery>, QueryRejection>,
) -> Response {
    let Ok(Query(q)) = query else {
        return text(400, "bad query\n");
    };
    let limit = q.limit.unwrap_or(20);
    let offset = q.offset.unwrap_or(0);
    if !(1..=100).contains(&limit) || offset < 0 {
        return text(400, "limit is 1 to 100, offset 0 or more\n");
    }
    let (limit, offset) = (limit as usize, offset as usize);
    let matching: Vec<&User> = match &q.role {
        Some(role) => all.iter().filter(|u| &u.role == role).collect(),
        None => all.iter().collect(),
    };
    let end = (offset + limit).min(matching.len());
    let users = if offset < end {
        matching[offset..end].to_vec()
    } else {
        Vec::new()
    };
    json(
        200,
        &Page {
            total: matching.len(),
            offset,
            users,
        },
    )
}

async fn one(State(all): State<Arc<Vec<User>>>, Path(id): Path<String>) -> Response {
    match id.parse::<usize>() {
        Ok(id) if id >= 1 && id <= all.len() => json(200, &all[id - 1]),
        _ => text(404, "no such user\n"),
    }
}

async fn order(body: Result<Json<Order>, JsonRejection>) -> Response {
    let Ok(Json(o)) = body else {
        return text(400, "bad order\n");
    };
    if o.items.is_empty() || o.items.len() > 100 {
        return text(400, "an order has 1 to 100 items\n");
    }
    let mut lines = Vec::with_capacity(o.items.len());
    let mut subtotal = 0;
    for item in o.items {
        if item.quantity < 1 || item.unit_price_cents < 0 {
            return text(400, "a quantity is 1 or more, a price 0 or more\n");
        }
        let total = item.quantity * item.unit_price_cents;
        subtotal += total;
        lines.push(Line {
            sku: item.sku,
            quantity: item.quantity,
            total_cents: total,
        });
    }
    let tax = subtotal / 10;
    json(
        201,
        &Receipt {
            customer_id: o.customer_id,
            lines,
            subtotal_cents: subtotal,
            tax_cents: tax,
            total_cents: subtotal + tax,
        },
    )
}

async fn signed_in(req: Request, next: Next) -> Response {
    match req.headers().get(header::AUTHORIZATION) {
        Some(v) if v.as_bytes() == b"Bearer bench-token" => next.run(req).await,
        _ => text(401, "sign in\n"),
    }
}

#[tokio::main]
async fn main() {
    let port = std::env::args().nth(1).unwrap_or_else(|| "8080".into());
    let all = Arc::new(users());
    let api = Router::new()
        .route("/users", get(list))
        .route("/users/{id}", get(one))
        .route("/orders", post(order))
        .layer(middleware::from_fn(signed_in))
        .with_state(all);
    let app = Router::new().route("/health", get(health)).nest("/api", api);
    let listener = tokio::net::TcpListener::bind(format!("127.0.0.1:{port}"))
        .await
        .unwrap();
    println!("listening on {port}");
    axum::serve(listener, app).await.unwrap();
}
