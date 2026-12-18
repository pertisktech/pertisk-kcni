mod cni;

use pertisk_common::CNI_VERSION;

fn main() {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    if let Err(err) = cni::run() {
        let msg = format!("{err:#}");
        eprintln!("{msg}");
        let payload = serde_json::json!({
            "cniVersion": CNI_VERSION,
            "code": 100,
            "msg": msg,
        });
        println!("{payload}");
        std::process::exit(1);
    }
}
