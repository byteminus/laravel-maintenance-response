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
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.get("/", || async { "Application response" });
            });
        })
        .with_middleware(move |middleware, _| {
            middleware.prepend(layer(maintenance.clone()));
        })
        .run()
}
