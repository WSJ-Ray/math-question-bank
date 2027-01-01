use super::*;
use crate::model::{build, source_text};
fn payload() -> Value {
    json!({"title":"标题","questions":[{"id":1,"score":0,"solution_space_lines":2},{"id":2,"score":3}],"section_order":["detailed_answer","single_choice"]})
}
#[test]
fn ids_and_fields() {
    for v in [
        json!({"questions":[]}),
        json!({"questions":[{"id":1},{"id":"1"}]}),
        json!({"questions":[{"id":true}]}),
        json!({"questions":[{"id":"../1"}]}),
    ] {
        assert!(ids(&v).is_err());
    }
    let s = "中🟢见例1。";
    let refs = json!([{"field":"content","start":3,"end":5,"text":"例1","seq_num":6,"status":"resolved","field_sha256":hash(s)},{"field":"content","start":3,"end":5,"text":"例1","label_key":"例2","status":"target_deleted","field_sha256":hash(s)}]);
    let mut q = json!({"content":s,"question_references":refs});
    assert_eq!(
        source_text(&q, "content"),
        "中🟢见题库第 6 题（原例1；例2目标已删除）。"
    );
    q["content"] = "中🟢见例1。已改".into();
    assert_eq!(source_text(&q, "content"), q["content"].as_str().unwrap());
}
#[test]
fn native_content_and_teacher_boundaries() {
    let q1 = json!({"id":1,"question_type":"detailed_answer","content":"<!-- MathBank source attribution:\n作者\n-->\n\n证明 $\\frac{1}{x}$","answer_markdown":"保密 ![答案](/static/uploads/secret.png)","image_paths":["/static/uploads/secret.png"]});
    let q2 = json!({"id":2,"question_type":"single_choice","content":"第二题","answer_markdown":"答案二"});
    let qs = [q1, q2];
    let p = payload();
    let student = build(&p, &qs, false, false).unwrap();
    let t = render::latex(&student, "");
    assert!(t.contains("（0分）"));
    assert!(!t.contains("保密") && !t.contains("secret.png") && !t.contains("作者"));
    assert!(t.find("证明").unwrap() < t.find("第二题").unwrap());
    let bad = json!({"questions":[{"id":1,"score":105},{"id":2}]});
    assert!(build(&bad, &qs, false, false).is_err());
}
#[test]
fn unsupported_commands_are_not_executed() {
    for input in [
        r"$\input{local}$",
        r"$\begin{document}x\end{document}$",
        r"$x^^41$",
        r"\begin{tikzpicture}\draw [unregistered] (0,0)--(1,1);\end{tikzpicture}",
        r"$\frac{x}{y$",
        r"$x_2",
        r"$\end{matrix}$",
    ] {
        let q = json!({"id":1,"question_type":"single_choice","content":input});
        assert!(
            build(&json!({"questions":[{"id":1}]}), &[q], false, false).is_err(),
            "unexpected input accepted"
        );
    }
}

#[test]
fn legacy_school_notation_fixture_is_consumed_without_rewriting_storage() {
    let samples: Value = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/school_math_symbols.json"
    ))
    .unwrap();
    let mut n = 0;
    for sample in samples["samples"].as_array().unwrap() {
        let input = sample["latex"].as_str().unwrap();
        let id = sample["id"].as_str().unwrap();
        let q = json!({"question_type":"detailed_answer","id":1,"content":format!("已知 \u{24}{input}\u{24}。")});
        let result = build(
            &json!({"questions":[{"id":1,"score":0}]}),
            std::slice::from_ref(&q),
            false,
            false,
        );
        let supported = sample["scope"] != "custom_shorthand"
            && !matches!(id, "blackboard_mathds" | "blackboard_mathbbm");
        assert_eq!(result.is_ok(), supported, "{id}");
        n += usize::from(supported);
    }
    assert_eq!(n, 114);
}
#[test]
fn blanks_never_publish_private_answers_or_answer_images() {
    let q = json!({"id":1,"question_type":"fill_in_blank","content":r"数值 \fillin[width=2cm][$SECRET$]；又 $x=\fillin[9]$。","answer_markdown":"另解"});
    let p = json!({"questions":[{"id":1}]});
    let d = build(&p, std::slice::from_ref(&q), false, false).unwrap();
    let tex = render::latex(&d, "");
    assert!(!tex.contains("SECRET") && !tex.contains("[9]"));
    let d = build(&p, &[q], true, false).unwrap();
    assert!(render::latex(&d, "").contains("SECRET"));
}

#[test]
fn raster_word_text_and_tables_require_no_optional_components() {
    let dir = tempfile::tempdir().unwrap();
    let p = mathbank_storage::native_library::create(&dir.path().join("new-bank")).unwrap();
    let q = json!({"id":1,"question_type":"detailed_answer","content":"甲&乙 < 丙。\n\n|一|二|\n|---|---|\n|三|四|","answer_markdown":"PRIVATE"});
    let options = json!({"title":"语文无公式","as_single_docx":true,"formula_mode":"raster","questions":[{"id":1,"solution_space_lines":2,"page_break_after":true},{"id":2,"page_break_after":true}]});
    let qs = [
        q,
        json!({"id":2,"question_type":"detailed_answer","content":"SECOND"}),
    ];
    let out = export(&p, "word", &options, &qs).unwrap();
    let breaks = |opts: &Value, teacher| {
        build(opts, &qs, teacher, false)
            .unwrap()
            .blocks
            .iter()
            .filter(|b| matches!(b, model::Block::PageBreak))
            .count()
    };
    assert_eq!(breaks(&options, false), 1);
    assert_eq!(breaks(&options, true), 1);
    let mut answers = options.clone();
    answers["answer_mode"] = "answers_only".into();
    assert_eq!(breaks(&answers, true), 0);
    assert_eq!(out.native, 0);
    assert_eq!(out.fallback, 0);
    let mut ar = zip::ZipArchive::new(Cursor::new(out.bytes)).unwrap();
    let body = ar.by_name("word/document.xml").unwrap();
    let mut xml = String::new();
    use std::io::Read;
    body.take(1 << 20).read_to_string(&mut xml).unwrap();
    assert!(xml.contains("甲&amp;乙") && xml.contains("&lt;") && !xml.contains("PRIVATE"));
    assert_eq!(xml.matches("<w:pageBreakBefore/>").count(), 1);
    assert!(!xml.contains("P9PageBreak"));
    assert!(xml.contains("<w:tbl>") && xml.contains("11906") && xml.contains("w:keepNext"));
    let mut reader = quick_xml::Reader::from_str(&xml);
    while !matches!(reader.read_event().unwrap(), quick_xml::events::Event::Eof) {}
}
#[test]
fn historical_preflight_read_is_bounded_and_id_checked() {
    let dir = tempfile::tempdir().unwrap();
    let p = mathbank_storage::native_library::create(&dir.path().join("new-bank")).unwrap();
    let target = preflights(&p);
    files::descend(p.root(), &target, true).unwrap();
    let good = "0123456789abcdef0123456789abcdef";
    let path = target.join(format!("{good}.json"));
    fs::write(
        &path,
        json!({"id":good,"version":1,"status":"blocked","legacy":true}).to_string(),
    )
    .unwrap();
    assert_eq!(report(&p, good).unwrap()["legacy"], true);
    assert_eq!(report(&p, "../bad").unwrap_err().status, 404);
    fs::write(
        path,
        json!({"id":"mismatched","version":1,"status":"passed"}).to_string(),
    )
    .unwrap();
    assert_eq!(report(&p, good).unwrap_err().status, 404);
}

#[test]
fn v4_paper_stem_and_teacher_mode_stay_local_to_the_paper() {
    let qs = [json!({
        "id":1,"content":"BANK ORIGINAL","question_type":"detailed_answer",
        "answer_markdown":"TEACHER ANSWER","image_paths":["/static/uploads/original.png"]
    })];
    let mut p = json!({"questions":[{"id":1,"content_override":"LOCAL EDIT"}]});
    let tex = |p: &Value, teacher| render::latex(&build(p, &qs, teacher, false).unwrap(), "");
    let student = tex(&p, false);
    assert!(student.contains("LOCAL EDIT"));
    assert!(!student.contains("BANK ORIGINAL") && !student.contains("TEACHER ANSWER"));
    assert!(!student.contains("original.png"));
    let teacher = tex(&p, true);
    assert!(teacher.contains("LOCAL EDIT") && teacher.contains("TEACHER ANSWER"));
    p["answer_mode"] = "answers_only".into();
    let answers = tex(&p, true);
    assert!(!answers.contains("LOCAL EDIT") && answers.contains("TEACHER ANSWER"));
    assert_eq!(student, tex(&p, false));
    p["questions"][0]["content_override"] = Value::Null;
    assert!(tex(&p, false).contains("BANK ORIGINAL"));
    for value in [json!(" "), json!(12), json!("x".repeat(500_001))] {
        p["questions"][0]["content_override"] = value;
        assert!(build(&p, &qs, false, false).is_err());
    }
    assert_eq!(qs[0]["content"], "BANK ORIGINAL");
}

#[test]
fn number_before_slicing_a_partial_exam() {
    let kinds = [
        "detailed_answer",
        "single_choice",
        "custom",
        "multi_choice",
        "single_choice",
    ]
    .map(String::from);
    assert_eq!(
        paper_numbers("exam_19", &Value::Null, &Value::Null, &kinds),
        [Some(15), Some(1), None, Some(9), Some(2)]
    );
    assert_eq!(
        paper_numbers(
            "quiz",
            &json!(["custom", "multi_choice"]),
            &Value::Null,
            &kinds
        ),
        [Some(5), Some(3), Some(1), Some(2), Some(4)]
    );
}

#[test]
#[ignore = "requires installed XeLaTeX, Pandoc and pdftotext"]
fn upstream_bundle_and_editable_word_page_breaks() {
    use std::io::Read;
    let temp = tempfile::tempdir().unwrap();
    let project =
        mathbank_storage::native_library::create(&temp.path().join("synthetic-paper")).unwrap();
    let uploads = project.root().join("static/uploads");
    std::fs::create_dir_all(&uploads).unwrap();
    image::RgbImage::new(400, 200)
        .save(uploads.join("fixture.png"))
        .unwrap();
    let qs = [
        json!({"id":1,"question_type":"single_choice","content":"FIRST $x^2$\n\n![示意图](/static/uploads/fixture.png)","image_layouts":{"fixture.png":{"size":"small","align":"center"}},"answer_markdown":"TEACHER"}),
        json!({"id":2,"question_type":"detailed_answer","content":"SECOND $x+2$","answer_markdown":"PRIVATE"}),
    ];
    let mut opts = json!({"paper_type":"exam","title":"分页验证","questions":[{"id":1,"score":0,"page_break_after":true},{"id":2,"solution_space_lines":0,"page_break_after":true}],"as_single_docx":true});
    let bundle = export(&project, "bundle", &opts, &qs).unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(bundle.bytes)).unwrap();
    for teacher in [false, true] {
        let name = if teacher {
            "参考答案与解析"
        } else {
            "试卷正文"
        };
        let mut pdf = Vec::new();
        archive
            .by_name(&format!("{name}.pdf"))
            .unwrap()
            .read_to_end(&mut pdf)
            .unwrap();
        let file = temp.path().join(format!("{teacher}.pdf"));
        std::fs::write(&file, pdf).unwrap();
        let out = std::process::Command::new("pdftotext")
            .arg(file)
            .arg("-")
            .output()
            .unwrap();
        assert!(out.status.success());
        let text = String::from_utf8(out.stdout).unwrap();
        let pages: Vec<_> = text.trim_end().split('\x0c').collect();
        assert_eq!(pages.len(), 2);
        assert!(pages[0].contains("FIRST") && pages[1].contains("SECOND"));
        assert_eq!(text.contains("PRIVATE"), teacher);
        opts["include_answers"] = teacher.into();
        let docx = export(&project, "word", &opts, &qs).unwrap();
        let mut doc = zip::ZipArchive::new(Cursor::new(docx.bytes)).unwrap();
        let mut xml = String::new();
        doc.by_name("word/document.xml")
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        assert_eq!(xml.matches("<w:pageBreakBefore/>").count(), 1);
        assert!(xml.contains("<m:oMath") && !xml.contains("P9PageBreak"));
        assert_eq!(xml.contains("PRIVATE"), teacher);
        assert!(xml.contains("<w:drawing>"));
        assert!(xml.contains(r#"w:left="1440""#));
        assert!(doc.file_names().any(|name| name.starts_with("word/media/")));
    }
}
