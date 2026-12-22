use mathbank_document::imports::draft_tex_archive;
use serde_json::json;
use std::io::{Cursor, Write};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

const LIMIT: usize = 512 << 10;

fn archive(parts: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in parts {
        zip.start_file(
            *name,
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
        )
        .unwrap();
        zip.write_all(content.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn project_expands_static_children_preserves_formulas_and_records_source_order() {
    let a = r"\question 已知 $x=1$。
【答案】\(1\)
";
    let b = r"\question 计算 \(\frac{1}{2}+\frac{1}{2}\)。
";
    let main = r"\documentclass{exam}
\begin{document}
\begin{questions}
% \input{不会查找}
\input{题目/甲}
\include{题目/乙.tex}
\end{questions}
\end{document}
";
    let bytes = archive(&[
        ("套卷/main.tex", main),
        ("套卷/题目/甲.tex", a),
        ("套卷/题目/乙.tex", b),
        ("套卷/not-used.tex", "这份文件不参与拆题"),
        ("套卷/说明.txt", "原样保留"),
    ]);
    let result = draft_tex_archive(&bytes, "函数试卷", LIMIT).unwrap();
    assert_eq!(result["status"], "success");
    assert_eq!(result["questions"][0]["content"], r"已知 $x=1$。");
    assert_eq!(result["questions"][0]["answer_markdown"], r"\(1\)");
    let source = result["source"].as_str().unwrap();
    assert!(source.contains(a) && source.contains(b));
    assert!(source.contains(r"% \input{不会查找}"));
    assert!(!source.contains("这份文件不参与拆题"));
    assert_eq!(
        result["tex_diagnostics"]["tex_project"],
        json!({"entry":"套卷/main.tex","files":["套卷/main.tex","套卷/题目/甲.tex","套卷/题目/乙.tex"],"visits":3})
    );
}

#[test]
fn missing_ambiguous_dynamic_or_incomplete_projects_do_not_produce_cards() {
    for parts in [
        vec![("main.tex", "\\input{missing}\n")],
        vec![
            ("main.tex", "\\input{child}\n"),
            ("child.tex", "\\include{main}\n"),
        ],
        vec![("x/main.tex", "1. 内容"), ("y/main.tex", "1. 另一份")],
        vec![("main.tex", "\\input{../elsewhere}\n")],
        vec![
            ("main.tex", "\\input{child}\n"),
            ("child.tex", "\\includegraphics{figure.png}"),
        ],
        vec![("main.tex", "\\input{\\dynamic}\n")],
        vec![
            ("main.tex", "\\input{child}\n"),
            ("child.tex", "\\begin{document}题目\\end{document}"),
        ],
        vec![
            ("main.tex", "\\iffalse\n\\input{child}\n\\fi\n"),
            ("child.tex", "1. 题目"),
        ],
        vec![("main.tex", "1. 题"), ("MAIN.TEX", "1. 同名文件")],
    ] {
        assert!(
            draft_tex_archive(&archive(&parts), "", LIMIT).is_err(),
            "{parts:?}"
        );
    }
    assert!(draft_tex_archive(b"not a ZIP", "", LIMIT).is_err());
    assert!(draft_tex_archive(&archive(&[("main.tex", &"供测试".repeat(1000))]), "", 128).is_err());
}
