//! HTML rendering. The template is compiled into the binary.

use minijinja::{Environment, context};

use crate::view::View;

const TEMPLATE: &str = include_str!("../templates/dashboard.html");

pub fn html(view: &View) -> anyhow::Result<String> {
    let mut env = Environment::new();
    env.add_template("dashboard.html", TEMPLATE)?;
    Ok(env
        .get_template("dashboard.html")?
        .render(context! { v => minijinja::value::Serde(view) })?)
}
