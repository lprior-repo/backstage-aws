use super::{Check, CheckStatus, Report, ReportStatus};

pub(super) fn render(report: &Report) -> String {
    let mut html = String::from(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>backstage-aws local verification</title>\n<style>\n",
    );
    html.push_str(CSS);
    html.push_str("</style>\n</head>\n<body>\n<main>\n");
    let banner = match report.status {
        ReportStatus::LocalChecksPassed => "pass",
        ReportStatus::LocalChecksFailed => "fail",
    };
    html.push_str("<header class=\"banner ");
    html.push_str(banner);
    html.push_str("\">\n<p class=\"kicker\">Local verification only</p>\n<h1>");
    push_text(&mut html, report.status.heading());
    html.push_str("</h1>\n<p>");
    push_text(&mut html, &report.summary);
    html.push_str("</p>\n<p class=\"note\">The AWS SDK was not called. terraform apply was not run. A pass on this page is not a live account, the attested v0.1.0 release, GitHub OIDC, Route 53, or <code>up --approve</code>.</p>\n</header>\n");
    section(
        &mut html,
        "Verified locally",
        "These checks ran on this machine. Each row is an observed result.",
        &report.verified_locally,
    );
    section(
        &mut html,
        "Not verified",
        "These items did not run. A local pass does not make them true.",
        &report.not_verified,
    );
    html.push_str("<footer><p>Report file: ");
    push_text(&mut html, &report.html_path);
    html.push_str("</p><p>Offline checks are not live AWS, recovery, sign-in, or five-minute startup evidence.</p></footer>\n</main>\n</body>\n</html>\n");
    html
}

fn section(html: &mut String, title: &str, intro: &str, checks: &[Check]) {
    html.push_str("<section>\n<h2>");
    push_text(html, title);
    html.push_str("</h2>\n<p>");
    push_text(html, intro);
    html.push_str("</p>\n");
    if checks.is_empty() {
        html.push_str("<p class=\"note\">None.</p>\n</section>\n");
        return;
    }
    html.push_str("<ol>\n");
    for check in checks {
        html.push_str("<li><p><span class=\"id\">");
        push_text(html, &check.id);
        html.push_str("</span> <span class=\"pill ");
        html.push_str(check.status.class_name());
        html.push_str("\">");
        push_text(html, check.status.label());
        html.push_str("</span></p><p class=\"detail\">");
        push_text(html, &check.detail);
        html.push_str("</p></li>\n");
    }
    html.push_str("</ol>\n</section>\n");
}

fn push_text(html: &mut String, text: &str) {
    for character in text.chars() {
        match character {
            '&' => html.push_str("&amp;"),
            '<' => html.push_str("&lt;"),
            '>' => html.push_str("&gt;"),
            '"' => html.push_str("&quot;"),
            _ => html.push(character),
        }
    }
}

const CSS: &str = "body{margin:0;background:#f4f1ea;color:#1c1915;font:16px/1.45 system-ui,sans-serif}main{max-width:52rem;margin:0 auto;padding:1.5rem}h1,h2{line-height:1.2}h1{margin:0 0 .4rem;font-size:1.8rem}h2{margin:0 0 .4rem;font-size:1.25rem}.kicker{margin:0;font-size:.8rem;letter-spacing:.04em;text-transform:uppercase}.banner{border-radius:12px;padding:1rem 1.2rem;margin-bottom:1rem}.pass{background:#e4f3e7}.fail{background:#fde7e4}.note{color:#3f3a33}section,footer{background:#fff;border-radius:12px;padding:1rem 1.2rem;margin:1rem 0}ol{list-style:none;padding:0;margin:0}li{padding:.7rem 0;border-top:1px solid #ece7dc}li:first-child{border-top:0}.id{font-family:ui-monospace,monospace}.pill{font-size:.75rem;font-weight:700;letter-spacing:.03em;text-transform:uppercase}.passed{color:#0d6b32}.failed{color:#9d1c14}.not-checked{color:#6a5420}.detail{margin:.25rem 0 0;color:#333}code{font-family:ui-monospace,monospace}@media (max-width:40rem){main{padding:1rem}}";

impl ReportStatus {
    pub(super) const fn heading(self) -> &'static str {
        match self {
            Self::LocalChecksPassed => "Local checks passed",
            Self::LocalChecksFailed => "Local checks failed",
        }
    }
}

impl CheckStatus {
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Passed => "Passed",
            Self::Failed => "Failed",
            Self::NotChecked => "Not checked",
        }
    }

    pub(super) const fn class_name(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::NotChecked => "not-checked",
        }
    }
}
