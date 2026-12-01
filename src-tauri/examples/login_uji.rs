//! Uji ujung ke ujung: cargo run --example login_uji -- <email> <server>
//! Mencetak URL login, menunggu callback, lalu menampilkan folder.
#[tokio::main]
async fn main() {
    let a: Vec<String> = std::env::args().collect();
    let server = lettra_lib::discovery::server_url(&a[1], Some(&a[2])).unwrap();
    let tokens = lettra_lib::auth::flow::login(&server, &a[1], |u| { println!("BUKA: {u}"); Ok(()) }).await.unwrap();
    println!("refresh_token: {}", if tokens.refresh_token.is_some() { "ada" } else { "tidak ada" });
    let session = lettra_lib::jmap::Session::connect(&server, format!("Bearer {}", tokens.access_token)).await.unwrap();
    let r = session.call("Mailbox/get", serde_json::json!({})).await.unwrap();
    for f in r["list"].as_array().unwrap() {
        println!("FOLDER {} | {}", f["name"], f["role"]);
    }
}
