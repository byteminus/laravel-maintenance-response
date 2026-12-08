# Laravel Maintenance Response

A Tower layer for planned outages in Laravel Rust applications. When enabled,
it returns HTTP 503 with `Retry-After` and `Cache-Control: no-store`. The layer
forwards traffic normally when disabled.

## Install

Add the GitHub release to your Laravel Rust app's `Cargo.toml`:

```toml
[dependencies]
laravel-maintenance-response = { git = "https://github.com/byteminus/laravel-maintenance-response", tag = "v1.0.0" }
```

## Register in Laravel Rust

In your application builder, wrap the Tower layer with Laravel's
[`laravel::http::layer`](https://laravel.com/rust/docs/middleware#tower-layers).
This example enables maintenance only when the process environment sets
`APP_MAINTENANCE=true`.

```rust,ignore
use std::process::ExitCode;

use laravel::{http::layer, Application};
use laravel_maintenance_response::MaintenanceLayer;

fn main() -> ExitCode {
    let maintenance = match std::env::var("APP_MAINTENANCE").as_deref() {
        Ok("true") => {
            MaintenanceLayer::enabled(300, "Scheduled maintenance. Please try again soon.")
                .expect("the maintenance response is valid")
        }
        _ => MaintenanceLayer::disabled(),
    };

    Application::configure()
        .with_middleware(move |middleware, _| {
            middleware.prepend(layer(maintenance.clone()));
        })
        .run()
}
```

The example applies maintenance globally. To keep a probe open, apply
`layer(maintenance.clone())` to selected routes or route groups instead, and
leave the probe route outside those groups. Restart or redeploy the process
after changing `APP_MAINTENANCE`. The complete [Laravel example](examples/laravel) includes a route. Check it with `cargo check --manifest-path examples/laravel/Cargo.toml`.

The retry delay is measured in seconds and must be between 1 and 86,400.
It advises clients when to try again. It does not schedule recovery.
The message must be nonblank and at most 1,024 UTF-8 bytes. The body is
plain text for ordinary requests, and empty for HEAD.

## Tower example

```rust
use axum::{routing::get, Router};
use laravel_maintenance_response::MaintenanceLayer;

let maintenance = MaintenanceLayer::enabled(300, "Scheduled maintenance.")?;
let app: Router = Router::new()
    .route("/", get(|| async { "Application response" }))
    .layer(maintenance);
# Ok::<(), laravel_maintenance_response::ConfigError>(())
```

Run `cargo test` to exercise configuration bounds and HTTP responses.

MIT licensed.


See the package documentation for Laravel Rust integration. This release documents compatibility with the Laravel Rust 0.2 API.
