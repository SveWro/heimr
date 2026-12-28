use crate::copies;
use crate::ctx::Ctx;
use crate::edit::{declare_file, FileOptions};
use crate::layers;
use crate::tomlutil::{self, Layer};
use crate::ui;
use toml_edit::{DocumentMut, TableLike};

fn files<'d>(doc: &'d DocumentMut, layer: &Layer) -> Option<&'d dyn TableLike> {
    tomlutil::nested_ref(tomlutil::layer_table_ref(doc, layer)?, &["files"])
}

fn mode(doc: &DocumentMut, layer: &Layer, rel: &str) -> Option<String> {
    let modes = files(doc, layer)?.get("mode")?.as_table_like()?;
    modes.get(rel)?.as_str().map(String::from)
}

fn is_early(doc: &DocumentMut, layer: &Layer, rel: &str) -> bool {
    let list = files(doc, layer).and_then(|f| f.get("early")?.as_array());
    list.is_some_and(|list| tomlutil::array_contains(list, rel))
}

fn chains(ctx: &Ctx) -> Vec<Vec<Layer>> {
    let mut macs = ctx.other_machines();
    macs.push(ctx.machine.clone());
    let chain = |mac: &String| layers::chain(&ctx.config.profiles_for(mac), mac);
    let mut chains: Vec<Vec<Layer>> = macs.iter().map(chain).collect();
    let profiles = ctx.config.root.profile.keys().cloned().map(Layer::Profile);
    let unused = profiles.filter(|p| !chains.iter().any(|chain| chain.contains(p)));
    let unused: Vec<Vec<Layer>> = unused.map(|p| vec![Layer::Shared, p]).collect();
    chains.extend(unused);
    chains
}

pub fn keep_above(ctx: &Ctx, doc: &mut DocumentMut, rel: &str, removed: &Layer) {
    let (had, early) = (mode(doc, removed, rel), is_early(doc, removed, rel));
    if had.is_none() && !early {
        return;
    }
    let chains = chains(ctx);
    let holds = |layer: &Layer| {
        let path = copies::copy_in(ctx, layer, rel).path;
        ctx.sys.exists(&path) && !ctx.sys.is_dir(&path)
    };
    for chain in &chains {
        let above = layers::above(chain, removed);
        let Some(holder) = layers::deciding(&above, &holds) else {
            continue;
        };
        let along = |c: &Vec<Layer>| !c.contains(&holder) || c.contains(removed);
        let to = match chains.iter().all(along) {
            true => Some(&holder),
            false => chain.last(),
        };
        let had = had.as_deref();
        let had = had.filter(|_| !above.iter().any(|l| mode(doc, l, rel).is_some()));
        let early = early && !above.iter().any(|l| is_early(doc, l, rel));
        let (Some(to), true) = (to, had.is_some() || early) else {
            continue;
        };
        let options = FileOptions::default().mode(had).early(early);
        if declare_file(doc, to, rel, options).is_ok() {
            let what = [
                had.map(|m| format!("mode {m}")),
                early.then(|| "early".into()),
            ];
            let what: Vec<String> = what.into_iter().flatten().collect();
            ui::note(&format!(
                "~/{rel} keeps {}, which {} now sets",
                what.join(" and "),
                to.label()
            ));
        }
    }
}
