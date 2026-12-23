//! 日志中可以单击的部分：项目内源文件的位置与网址。

use crate::project::Project;
use crate::util::regex;

#[derive(Clone, Debug)]
pub enum Target {
    Url(String),
    /// `method` 是文件名之前的类与方法名，用来区分同名文件。
    Source {
        file_name: String,
        method: String,
        line: u32,
    },
}

#[derive(Clone, Debug)]
pub struct Link {
    pub from: usize,
    pub to: usize,
    pub target: Target,
}

pub fn find(text: &str, project: &Project) -> Vec<Link> {
    let mut out = Vec::new();
    if text.contains(".kt:") || text.contains(".java:") {
        for found in regex!(r"([A-Za-z0-9_.$/<>-]*)\(([A-Za-z0-9_$-]+\.(?:kt|java)):([0-9]{1,8})\)").captures_iter(text) {
            let (_, [method, file_name, line]) = found.extract();
            if project.has_source(file_name) {
                let from = found.get(2).map_or(0, |part| part.start());
                let to = found.get(3).map_or(0, |part| part.end());
                let target = Target::Source { file_name: file_name.to_owned(), method: method.to_owned(), line: line.parse().unwrap_or(0) };
                out.push(Link { from, to, target });
            }
        }
    }
    if text.contains("://") {
        for found in regex!(r#"(?-u:\b)https?://[^\x00-\x20\x7F"'<>()\[\]{}]+"#).find_iter(text) {
            let url = found.as_str().trim_end_matches(['.', ',', ';', ':', '!', '?']);
            out.push(Link { from: found.start(), to: found.start() + url.len(), target: Target::Url(url.to_owned()) });
        }
    }
    out
}

pub fn at(text: &str, project: &Project, column: usize) -> Option<Link> {
    find(text, project).into_iter().find(|link| (link.from..link.to).contains(&column))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_urls_after_any_text() {
        let project = Project::new(std::path::PathBuf::new(), None, "");
        let urls = |text| find(text, &project).into_iter().map(|link| text[link.from..link.to].to_owned()).collect::<Vec<_>>();
        assert_eq!(urls("详见https://a.b/c，(http://x.y/?q=1)."), ["https://a.b/c，", "http://x.y/?q=1"]);
        assert!(urls("xhttps://a.b ftp://c").is_empty());
    }
}
