use heimr::ctx::Ctx;
use heimr::system::RealSystem;

#[test]
fn a_wallpaper_folder_the_disk_folds_into_the_repository_is_refused() {
    let base = std::env::temp_dir().join(format!("heimr-wallpaper-live-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = base.join("home");
    let repo = home.join("Developer/Caf\u{e9} Stra\u{df}e");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(home.join("Library")).unwrap();
    std::env::set_var("HEIMR_HOME", &home);
    let folds = home.join("Developer/CAF\u{c9} STRASSE").exists();
    let normalizes = home.join("Developer/Cafe\u{301} Stra\u{df}e").exists();
    for (dir, why) in [
        (
            "~/Developer/CAF\u{c9} STRASSE/new",
            folds.then_some("inside the repository"),
        ),
        (
            "~/Developer/Cafe\u{301} Stra\u{df}e/new",
            normalizes.then_some("inside the repository"),
        ),
        (
            "~/Developer/Caf\u{e9} Stra\u{df}e/new",
            Some("inside the repository"),
        ),
        ("~/LIBRARY/LaunchAgents", Some("is not allowed")),
        ("~/Pictures/walls", None),
    ] {
        std::fs::write(
            repo.join("heimr.toml"),
            format!("[settings]\nwallpaper_dir = \"{dir}\"\n\n[machine.T]\n\n[wallpaper]\nsource = \"url\"\nurl = \"https://pictures.example/beach.jpg\"\nsha256 = \"{}\"\n", "0".repeat(64)),
        )
        .unwrap();
        let sys = RealSystem;
        let ctx = Ctx::load(
            &sys,
            Some(repo.clone()),
            Some("T".into()),
            Some(base.join("state/state.json")),
        )
        .unwrap();
        let found = heimr::areas::wallpaper::target(&ctx, ctx.desired.wallpaper.as_ref().unwrap());
        match why {
            Some(why) => assert!(
                found
                    .as_ref()
                    .is_err_and(|e| format!("{e:#}").contains(why)),
                "{dir}: {found:?}"
            ),
            None => assert!(found.is_ok(), "{dir}: {found:?}"),
        }
    }
    let _ = std::fs::remove_dir_all(&base);
}
