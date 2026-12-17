use gcloud_auth::AuthManager;
use gcloud_core::{GlobalFlags, RuntimeContext};
use gcloud_http::HttpClient;
use std::io::Read;

pub fn run_git_credential(args: &[String]) -> i32 {
    let action = args.first().map(|s| s.as_str()).unwrap_or("get");
    if action != "get" {
        return 0;
    }

    let mut input = String::new();
    let _ = std::io::stdin().read_to_string(&mut input);

    let ctx = RuntimeContext::new(GlobalFlags::default(), "gcloud.auth.git-helper".into());
    let Ok(http) = HttpClient::from_context(&ctx) else {
        return 1;
    };
    let account = ctx.account().unwrap_or_else(|| "None".to_string());
    match AuthManager::get_access_token(&ctx, &http) {
        Ok(tok) => {
            println!("username={account}");
            println!("password={tok}");
            0
        }
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}
