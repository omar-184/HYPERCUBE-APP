use super::*;
use crate::word::Picture;

fn block(name: &str) -> Area {
    area(RangeRef::parse(name).unwrap())
}

/// Sales by region and month, from A1 to D5.
fn sample() -> Book {
    let mut b = Book::blank(false);
    for (r, row) in [
        ["Region", "Month", "Sales", "Cost"],
        ["East", "1/1/2026", "10", "4"],
        ["West", "2/1/2026", "20", "9"],
        ["East", "3/1/2026", "30", "11"],
        ["North", "4/1/2026", "15", "3"],
    ]
    .iter()
    .enumerate()
    {
        for (c, text) in row.iter().enumerate() {
            b.pick(r as u32, c as u32);
            b.enter(text).unwrap();
        }
    }
    b
}

/// One line of a script: a place to select (`@A1:B2`), text to enter
/// (`=text`), an object to choose (`#chart`), or a tool with what it is
/// told (`home.bold on=yes; …`).
fn play(b: &mut Book, line: &str) -> Result<String> {
    if let Some(place) = line.strip_prefix('@') {
        return b.pick_named(place).map(|()| String::new());
    }
    if let Some(text) = line.strip_prefix(':') {
        return b.enter(text).map(|()| String::new());
    }
    if let Some(kind) = line.strip_prefix('#') {
        let id = b.objects().iter().rfind(|o| o.kind == kind).map(|o| o.id);
        b.choose(Some(id.ok_or_else(|| fail(format!("no {kind}")))?));
        return Ok(String::new());
    }
    let (id, told) = line.split_once(' ').unwrap_or((line, ""));
    let given: Vec<(String, String)> = told
        .split("; ")
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.replace(" / ", "\n")))
        .collect();
    b.use_tool(id, &given)
}

/// Every tool, used as a person would, on something it is for.
const SCRIPTS: &[&str] = &[
    // Words, notes and pages.
    "@A7|:Zxqtoolword recieved|@A1|review.spelling|review.addToDictionary|review.changeSpelling to=received; word=recieved|review.thesaurus word=good|review.newComment text=Look here|review.showNote|review.showAllNotes|view.showPageBreaks|view.pageBreakPreview|view.pageLayout|view.ruler on=no|view.ruler|view.normal",
    // Looks.
    "@A1:D5|home.bold on=yes|home.italic|home.underline style=double|home.doubleUnderline|home.strikethrough|home.superscript|home.subscript on=yes|home.fontName name=Arial|home.fontSize size=14|home.increaseFontSize|home.decreaseFontSize|home.fontColor color=C00000|home.fillColor color=FFFF00|home.borders preset=all; style=thin; color=0000FF|home.drawBorder range=B2:D4; edge=grid; style=dashed|home.alignLeft|home.alignCenter|home.alignRight|home.justify|home.alignTop|home.alignMiddle|home.alignBottom|home.wrapText on=yes|home.shrinkToFit on=yes|home.increaseIndent|home.decreaseIndent|home.orientation angle=45|home.orientation way=vertical|home.numberFormat format=Currency|home.numberFormat code=0.000|home.accounting symbol=€|home.percent|home.comma|home.increaseDecimal|home.decreaseDecimal|home.cellStyle name=Good|home.newCellStyle name=Mine; fromCell=A1|home.cellStyle name=Mine|home.lockCell",
    "@A1:B1|home.mergeCenter|home.unmergeCells|home.mergeAcross|home.unmergeCells|home.mergeCells|home.unmergeCells|home.formatCells style.font.bold=yes; style.font.color=FF0000; style.fill.fg=00FF00; style.align.h=Center; style.numFmt=0.0; style.protection.locked=no; style.align.readingOrder=RightToLeft",
    "@C2:C5|home.conditionalFormat rule.type=cellIs; rule.operator=greater; rule.value=15; rule.fill=FFC7CE; rule.ink=9C0006; rule.bold=yes|home.conditionalFormat rule.type=colorScale; rule.low=FF0000; rule.middle=FFFF00; rule.high=00FF00|home.conditionalFormat rule.type=dataBar; rule.color=0070C0|home.conditionalFormat rule.type=iconSet; rule.set=3Flags|home.conditionalFormat rule.type=expression; rule.formula==$C2>10; rule.preset=greenFill|home.conditionalFormat rule.type=timePeriod; rule.period=thisMonth|home.manageRules moveDown=1|home.manageRules delete=1|home.manageRules|home.clearRules|home.clearRules sheet=yes",
    "@A1:A2|edit.formatPainter|edit.formatPainter apply=C3:D4",
    // Rows, columns and sheets.
    "@B2|home.rowHeight rows=2:3; points=30|home.columnWidth cols=B:C; chars=20|home.autofitRowHeight|home.autofitColumnWidth|home.defaultWidth width=80|home.hideRows rows=3:4|home.unhideRows rows=2:5|home.hideColumns cols=B:B|home.unhideColumns cols=A:C|home.insertRows rows=2:3|home.deleteRows rows=2:3|home.insertColumns|home.deleteColumns|home.insertCells shift=down|home.deleteCells shift=up|sheet.moveColumns cols=C:C; before=1|home.insertSheet name=Two|sheet.rename name=Three|sheet.tabColor color=FF0000|sheet.move to=1; copy=yes|sheet.hide|sheet.unhide sheet=Three (2)|home.deleteSheet",
    // Filling, finding and clearing.
    "@F1:F2|range.fill input=1|edit.autoFill source=F1:F2; target=F1:F9; mode=series|edit.fillSeries step=2; direction=columns; type=linear|edit.fillDown|edit.fillRight|edit.fillUp|edit.fillLeft|@A1:D5|edit.find what=East; within=sheet|edit.replace what=East; with=Center; matchCase=yes|edit.goTo reference=B2|edit.goToSpecial kind=currentRegion|edit.copyMarkdown|edit.clearFormats|edit.clearComments|edit.clearHyperlinks|edit.clearContents|edit.clearAll|edit.selectAll|selection.currentRegion|selection.row|selection.column|selection.nextCorner",
    "@G1|:Dr Ali|@H1|:Ali|@G2|:Dr Mona|@G3|:Dr Omar|@H2|edit.flashFill|@H2:H3|edit.clearContents|@H2|data.flashFill",
    // Tables and slicers.
    "@A1:D5|insert.table header=yes; name=Sold|table.totalRow|table.totalFunction column=Sales; function=average|table.bandedRows|table.bandedColumns|table.firstColumn|table.lastColumn|table.headerRow on=yes|table.style style=TableStyleMedium9|table.rename name=Sales2026|insert.slicer column=Region|#slicer|slicer.toggle value=East|slicer.toggle value=West; multi=yes|slicer.clear|slicer.delete|table.insertSlicer column=Region|table.totalRow on=no|table.resize range=A1:D4|table.removeDuplicates columns=A|table.summarizePivot",
    "@A1:D5|home.formatAsTable style=TableStyleLight1|data.fromTableRange|table.convertToRange",
    // Charts.
    "@A1:A5,C1:C5|insert.recommendedCharts|insert.chartRecommendations|insert.chart type=column; title=Sales; at=F2|#chart|chart.set legend=right; dataLabels=yes; xTitle=Region|chart.switchRowColumn|chart.switchRowColumn|chart.addElement element=trendline; type=linear; series=1|chart.addElement element=dataTable; on=yes; dataTableKeys=yes|chart.quickLayout layout=3|chart.changeColors palette=accent3|chart.changeColors colors=FF0000 / 00FF00|chart.selectData range=Sheet1!A1:D5; byRows=no|chart.selectData removeSeries=1|chart.setValuesRange range=C2:C5|chart.formatSelection series=1; color=FF00FF|chart.axisValue min=5; max=٤٠; major=5; format=0.0|chart.errorBars type=percentage; amount=10|chart.errorBars type=custom; plus=D2:D5; series=1|chart.shapeFill color=EEEEEE|chart.changeType type=bar; subtype=stacked|chart.move at=B8|chart.changeType type=scatter|chart.setScatterSeriesX series=1; xRange=D2:D5|chart.axisAcross min=0|object.move width=300; height=200|chart.delete",
    "@A1:D5|insert.chart type=column; at=F2|#chart|chart.seriesAxis series=2; on=yes|chart.axisSecondary max=100|@A1:C5|insert.sparkline range=C2:D2; location=E2; type=column|@F1:G5|:1|@F2:G5|range.fill input=3|analysis.addSparklines type=line",
    "@F1|:Egypt|@F2|:العراق|@G1|:1|@G2|:2|@F1:G2|insert.mapChart title=Sales; area=world|#chart|chart.mapOptions area=onlyData; names=yes; values=yes; low=FFFFFF; middle=FFFF00; high=FF0000",
    "@A1:C5|insert.solidChart kind=column3D; title=Sales|#chart|chart.rotation3D turn=30; tilt=20; depth=150|chart.solidType kind=barOfPie|chart.secondPlot plot=pie; split=last; amount=2; size=60; gap=80|chart.solidType kind=flat",
    // Over the sheet.
    "@A1:D5|analysis.addTotal function=sum; direction=columns",
    "insert.shape kind=ellipse; at=F2; text=Hi; fill=FFFF00; line=000000|#shape|chart.shapeFill color=00FF00|chart.shapeOutline color=FF0000|object.move at=G3; rotation=30|object.setAnchorMode mode=absolute|arrange.rotate|arrange.bringForward toFront=yes|arrange.sendBackward|insert.textBox text=Note; at=H9|#shape|shape.setText text=Other|arrange.selectionPane|insert.icons name=chart; at=J2; color=0070C0|object.delete",
    "insert.wordArt style=Ember; text=Big; at=F2; fill=0070C0; outline=FFFFFF|#shape|wordArt.set text=Bigger; fontSize=40; shadow=808080|insert.equation latex=x^2; at=B9|#equation|equation.edit latex=y^3",
    "insert.button text=Go; command=home.bold|#control|control.format text=Run|control.assign command=home.italic|insert.slider link=$F$1; min=0; max=50|#control|control.setValue value=20|insert.spinButton link=$F$2; max=9",
    // Links and comments.
    "@A2|insert.link target=https://example.org; tooltip=Site|insert.link remove=yes|review.newNote text=Look|review.convertToComments|@B2|review.newComment text=Why?|review.replyComment text=Because|review.resolveComment|review.previousComment|review.nextComment|review.deleteComment|insert.symbol char=€|insert.checkbox|cell.toggleCheckbox",
    // Data.
    "@A1:D5|data.sort keys=C desc / A; header=yes|data.sortAscending column=A|data.sortDescending column=C|data.filter|data.filterBy column=A; values=East / West|data.filterBy column=C; custom.op=>; custom.value=12|data.filterBy column=C; top.count=2|data.reapply|data.clearFilter|data.filter|data.removeDuplicates columns=A; header=yes",
    "@G1|:a,b;c|data.textToColumns delimiters=, / ;|@G2|:a b|data.textToColumns space=yes; destination=G3|@C2:C5|data.validation type=whole; operator=between; formula1=1; formula2=20; errorTitle=No; dropdown=yes|data.circleInvalid|data.validation type=list; formula1=a,b|data.validation type=any; clear=yes",
    "@A2:A4|data.group rows=2:4|data.hideDetail rows=2:4|data.showDetail rows=2:4|data.showLevels rows=1|data.outlineSettings summaryBelow=no|data.ungroup rows=2:4|@A1:D5|data.subtotal groupBy=A; function=sum; columns=C",
    "@F1|:=C2*2|data.goalSeek set=F1; to=50; changing=C2|data.scenarioAdd name=Best; changing=C2:C3; values=40 / 50|data.scenarioManager|data.scenarioShow name=Best|data.scenarioSummary resultCells=F1|@Sheet1!A1|data.scenarioDelete name=Best|data.consolidate sources=Sheet1!C2:C5 / Sheet1!D2:D5; destination=H1|data.forecastSheet timeline=B1:B5; values=C1:C5; periods=2|@Sheet1!A1:D5|data.advancedFilter unique=yes; copyTo=K1|data.dataTable range=F1:G4; columnInput=C2",
    "@F1|:=SUM(C2:C5)|data.solver objective=F1; goal=max; variables=C2:C5; constraints=C2:C5 <= 40; reports=answer|@Sheet1!F1|data.solverSaveModel to=M1|data.solverLoadModel from=M1:M6|data.solverReport reports=answer|@Sheet1!F1|data.solverReset",
    "@C1:D5|data.analysisToolPak tool=descriptive; range=C1:D5; labels=yes; output=H1|data.analysisToolPak tool=regression; inputY=C2:C5; inputX=D2:D5|@Sheet1!A1|data.analysisToolPak tool=tTestEqual; range1=C2:C5; range2=D2:D5; alpha=0.05|data.analysisToolPak tool=randomNumberGeneration; distribution=normal; mean=1; standardDeviation=2; count=5; seed=1",
    // Pivot tables.
    "@A1:D5|insert.pivotTable rows=Region; values=Sales; destination=H6|@H6|pivot.insertSlicer field=Region; columns=2|slicer.toggle value=East|slicer.toggle value=West; multi=yes|slicer.clear|pivot.insertTimeline field=Month; level=days|timeline.period from=2026-01-01|timeline.level level=years|object.move at=N9|slicer.clear|slicer.delete",
    "@A1:D5|insert.pivotTable rows=Region; values=Sales; function=average; columns=Month; destination=H3|@I5|pivot.showDetails|@Sheet1!A1:D5|insert.recommendedPivotTables|@Sheet1!H4|pivot.fieldList|pivot.list|pivot.addField field=Cost; area=values; func=max|pivot.valueSettings field=Cost; showAs=percentOfGrandTotal; numberFormat=0.0|pivot.sort field=Region; order=desc|pivot.filter field=Region; selected=East / West|pivot.filter field=Region|pivot.group field=Month; by=quarters|pivot.collapse field=Region|pivot.layout layout=tabular; subtotals=none|pivot.grandTotals mode=off|pivot.subtotals mode=top|pivot.reportLayout layout=compact|pivot.style style=PivotStyleMedium2|pivot.calculatedField name=Net; formula==Sales-Cost|insert.pivotChart type=bar|pivot.refresh|data.refreshAll|pivot.changeSource source=Sheet1!A1:D4|pivot.options enableShowDetails=yes|pivot.moveField field=Month; from=columns; to=rows|pivot.removeField field=Month|pivot.delete",
    // Formulas.
    "@F1|formulas.insertFunction name=VLOOKUP|formulas.functions search=lookup|formulas.financial|formulas.logical|formulas.text|formulas.dateTime|formulas.lookupReference|formulas.mathTrig|formulas.moreFunctions category=Statistical|formulas.recentlyUsed|formulas.defineName name=Rate; refersTo==Sheet1!$C$2|formulas.nameManager|formulas.useInFormula name=Rate|formulas.pasteName name=Rate|formulas.pasteName list=yes; at=J1|formulas.deleteName name=Rate|@A1:D5|formulas.createFromSelection top=yes|@F1|:=C2+C3|@F2|:=1/0|@F3|:=F2|@F1|formulas.tracePrecedents|formulas.selectPrecedents|formulas.traceDependents|formulas.selectDependents|@F3|formulas.traceError|formulas.removeArrows|formulas.errorChecking|formulas.evaluateFormula|formulas.evaluate formula==1+1|formulas.showFormulas|formulas.convertToNumber|formulas.calculateNow|formulas.calculateSheet|formulas.calculationOptions mode=manual|formulas.watchWindow add=Sheet1!F1|formulas.autoSum function=SUM",
    // Review.
    "review.allowEditRanges action=add; title=Mine; range=B2:B3|review.allowEditRanges|review.protectSheet password=x; formatCells=yes|review.unprotectSheet password=x|review.protectWorkbook on=yes|review.protectWorkbook on=no|review.workbookStatistics|review.checkAccessibility",
    // View and pages.
    "@B2|view.freezePanes cell=B2|view.unfreezePanes|view.freezeTopRow|view.freezeFirstColumn|view.unfreezePanes|view.split|view.gridlines|view.headings|view.showZeros|view.showOutlineSymbols|view.showObjects|view.rightToLeft|view.customViews save=One|view.customViews show=One|view.customViews delete=One|pageLayout.orientation orientation=landscape|pageLayout.size paper=A3|pageLayout.margins preset=narrow|pageLayout.margins left=1|pageLayout.printArea range=A1:C5|pageLayout.printTitles rows=1:1|pageLayout.scaleToFit width=1; height=2|pageLayout.printGridlines|pageLayout.printHeadings|@C4|pageLayout.breaks insert=yes|pageLayout.breaks reset=yes|pageLayout.headerFooter header=&CTop; footer=&CPage &P|pageLayout.pageSetup centerH=yes; scale=80; paper=A5|pageLayout.theme name=Ocean|pageLayout.themeColors name=Ember|pageLayout.themeFonts major=Arial; minor=Arial|pageLayout.themeEffects name=Slate|pageLayout.background clear=yes|options.defaultAccounting currency=EUR|app.region region=en-GB|file.properties title=Report; author=Someone",
    // Macros and scripts.
    "@F1|python.set code=1+1; output=value|python.output mode=object",
    "@F1|macro.record name=Bold|home.bold|home.italic|macro.record stop=yes|macro.debug name=Bold|macro.debugBreak step=2|macro.debugGo|macro.debugStep|macro.debug name=Bold|macro.debugStop keep=yes",
    "@F1|macro.record name=Bold|home.bold|macro.record stop=yes|macro.list|macro.check name=Bold|macro.run name=Bold|macro.rename name=Bold; to=Strong|macro.delete name=Strong|automate.recordActions|home.italic|automate.recordActions stop=yes; name=Lean|automate.allScripts|automate.trustScripts|automate.runScript name=Lean|automate.deleteScript name=Lean|data.queriesConnections",
];

/// Tools the scripts leave to tests of their own, with files, ink or a
/// clipboard.
const ELSEWHERE: &[&str] = &[
    // The app's own switch, tried in hc-app.
    crate::outside::SWITCH,
    // Tried in `fonts`.
    "fonts.get",
    "fonts.file",
    "fonts.remove",
    "edit.pasteSpecial",
    "home.insertCopiedCells",
    "insert.picture",
    "data.fromTextCsv",
    "data.getData",
    "draw.pen",
    "draw.eraser",
    "draw.inkToShape",
    "arrange.align",
    "arrange.group",
];

#[test]
fn every_tool_does_something_a_person_would_ask() {
    let mut used: Vec<String> = Vec::new();
    let mut wrong = Vec::new();
    for script in SCRIPTS {
        let mut b = sample();
        for line in script.split('|') {
            if let Err(e) = play(&mut b, line) {
                wrong.push(format!("{line}: {e}"));
            }
            used.push(line.split(' ').next().unwrap_or_default().into());
        }
        // What was made can be saved and read again.
        let bytes = b.to_bytes("a.xlsx").unwrap();
        Book::open("a.xlsx", &bytes, None).unwrap();
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let missed: Vec<&str> = Book::tools()
        .iter()
        .map(|t| t.id)
        // Tried in `query_tests`, with files.
        .filter(|id| !id.starts_with("query."))
        // Tried in `models::tests`, with files.
        .filter(|id| !id.starts_with("model3d.") && *id != crate::models::INSERT)
        .filter(|id| !used.iter().any(|u| u == id) && !ELSEWHERE.contains(id))
        .collect();
    assert!(missed.is_empty(), "not tried: {missed:?}");
}

/// How many points of a picture have (nearly) this colour.
fn count(p: &Picture, color: [u8; 3]) -> usize {
    p.rgba
        .chunks_exact(4)
        .filter(|c| c[3] > 200 && (0..3).all(|i| c[i].abs_diff(color[i]) < 40))
        .count()
}

#[test]
fn cells_come_as_they_look() {
    let mut b = sample();
    for line in [
        "@A1:D1",
        "home.bold",
        "home.fillColor color=FFFF00",
        "@C2",
        "home.numberFormat code=0.00",
        "home.fontColor color=FF0000",
        "@A2:A3",
        "home.mergeCells",
        "home.borders preset=outside; color=0000FF",
        "@A7",
        ":مرحبا",
    ] {
        play(&mut b, line).unwrap();
    }
    let cells = b.cells(block("A1:D8"));
    let find = |row, col| {
        cells
            .iter()
            .find(|c| (c.at.top, c.at.left) == (row, col))
            .unwrap_or_else(|| panic!("{row},{col}"))
    };
    assert!(find(0, 0).bold);
    assert_eq!(find(0, 3).fill, Some([255, 255, 0]));
    assert_eq!(find(1, 2).text, "10.00");
    assert_eq!(find(1, 2).color, [255, 0, 0]);
    assert_eq!(find(1, 2).side, Side::Right);
    assert_eq!(find(1, 0).text, "East");
    // Two rows are one now.
    assert_eq!(find(1, 0).at, block("A2:A3"));
    assert_eq!(find(6, 0).side, Side::Right);
    let lines = b.borders(block("A1:D8"));
    assert!(lines.iter().any(|l| l.color == [0, 0, 255]));
}

#[test]
fn charts_and_shapes_are_drawn() {
    let mut b = sample();
    for line in [
        "@A1:A5,C1:C5",
        "insert.chart type=column; at=F2; width=400; height=300; title=مبيعات",
        "insert.shape kind=rectangle; at=F20; width=100; height=50; fill=FF0000; line=FF0000",
        "#shape",
        "object.move rotation=90",
        "insert.equation latex=\\frac{a}{b}; at=B9",
        "insert.icons name=check; at=J2; color=00FF00",
        "insert.button text=Go; command=home.bold",
        "insert.slider min=0; max=50",
        "@A1:D5",
        "insert.table header=yes; name=Sold",
        "insert.slicer column=Region; at=L2",
        "insert.sparkline range=C2:D2; location=E2; type=column",
    ] {
        play(&mut b, line).unwrap();
    }
    let all = b.objects();
    for kind in ["chart", "shape", "equation", "slicer", "control"] {
        assert!(all.iter().any(|o| o.kind == kind), "{kind}");
    }
    for o in &all {
        let p = b
            .draw_object(o.id, 2.0)
            .unwrap_or_else(|| panic!("{}", o.name));
        assert_eq!(p.width, (o.seen[2] * 2.0).round() as u32, "{}", o.name);
        let inked = p.rgba.chunks_exact(4).filter(|c| c[3] > 0).count();
        assert!(inked > 50, "{}: {inked}", o.name);
        if let Ok(dir) = std::env::var("HC_SHOW") {
            let name = format!("{dir}/{}-{}.rgba", o.id, o.kind);
            let mut out = format!("{} {}\n", p.width, p.height).into_bytes();
            out.extend(&p.rgba);
            std::fs::write(name, out).unwrap();
        }
    }
    // The turned one stands, all of it in the picture.
    let red = all.iter().find(|o| o.kind == "shape").unwrap();
    let p = b.draw_object(red.id, 1.0).unwrap();
    assert_eq!((p.width, p.height), (50, 100));
    assert!(count(&p, [255, 0, 0]) > 4800);
    assert_eq!(b.small_charts(block("A1:F6"), 1.0).len(), 1);
}

#[test]
fn a_slicer_and_a_slider_can_be_pressed() {
    let mut b = sample();
    for line in [
        "@A1:D5",
        "insert.table header=yes; name=Sold",
        "insert.slicer column=Region; at=L2",
        "insert.slider min=0; max=50; link=$F$1",
    ] {
        play(&mut b, line).unwrap();
    }
    let find = |b: &Book, kind| b.objects().into_iter().find(|o| o.kind == kind).unwrap();
    let slicer = find(&b, "slicer");
    assert!(b.press(slicer.id, 20.0, 40.0).unwrap());
    assert_eq!(b.height(2), 0.0, "West is out of view");
    let slider = find(&b, "control");
    let [.., w, h] = slider.rect;
    assert!(b.press(slider.id, w - 2.0, h - 2.0).unwrap());
    assert_eq!(b.shown(0, 5), "1");
    // Moved by hand.
    b.place(slider.id, [300.0, 200.0, 40.0, 160.0]).unwrap();
    let rect = find(&b, "control").rect;
    assert!((rect[0] - 300.0).abs() < 1.0 && (rect[1] - 200.0).abs() < 1.0);
    assert!((rect[2] - 40.0).abs() < 1.0);
    b.remove(slider.id).unwrap();
    assert!(b.objects().iter().all(|o| o.kind != "control"));
}

#[test]
fn copies_filters_and_undoes() {
    let mut b = sample();
    b.pick_area(block("A2:D2"));
    let copied = b.copy(false).unwrap();
    b.pick(6, 0);
    b.paste(&copied).unwrap();
    assert_eq!(b.shown(6, 0), "East");
    play(&mut b, "edit.pasteSpecial what=values").unwrap();
    play(&mut b, "home.insertCopiedCells at=A9").unwrap();
    assert_eq!(b.shown(8, 0), "East");
    b.act("undo").unwrap();
    assert_eq!(b.shown(8, 0), "");
    b.pick(0, 0);
    b.act("filter").unwrap();
    let values = b.filter_values();
    assert!(
        values.iter().any(|v| v.text == "West" && v.on),
        "{values:?}"
    );
    b.filter(&["West".into()]).unwrap();
    assert_eq!(b.height(1), 0.0);
    assert!(b.height(2) > 0.0);
    b.filter(&[]).unwrap();
    assert!(b.height(1) > 0.0);
}

#[test]
fn a_file_with_a_password_keeps_it() {
    let mut b = sample();
    b.set_password(Some("s3cret"));
    assert!(b.changed());
    let locked = b.to_bytes("a.xlsx").unwrap();
    let no = Book::open("a.xlsx", &locked, None).err().unwrap();
    assert_eq!(crate::asks_password(&no), Some(false), "{no}");
    let no = Book::open("a.xlsx", &locked, Some("no")).err().unwrap();
    assert_eq!(crate::asks_password(&no), Some(true), "{no}");
    let mut b = Book::open("a.xlsx", &locked, Some("s3cret")).unwrap();
    assert_eq!(b.shown(1, 0), "East");
    let again = b.to_bytes("a.xlsx").unwrap();
    assert!(Book::open("a.xlsx", &again, None).is_err());
    b.set_password(None);
    let open = b.to_bytes("a.xlsx").unwrap();
    assert!(Book::open("a.xlsx", &open, None).is_ok());
}

#[test]
fn every_kind_that_can_be_locked_stays_locked() {
    let mut b = sample();
    b.set_password(Some("s3cret"));
    for name in ["a.xlsx", "a.xlsm", "a.xltx", "a.xltm", "A.XLSM"] {
        let locked = b.to_bytes(name).unwrap();
        assert!(craft_offcrypto::is_encrypted(&locked), "{name} is open");
        let again = Book::open(name, &locked, Some("s3cret")).unwrap();
        assert_eq!(again.shown(1, 0), "East", "{name}");
        let twice = again.to_bytes(name).unwrap();
        assert!(
            craft_offcrypto::is_encrypted(&twice),
            "{name} lost its lock"
        );
    }
    for name in ["a.csv", "a.tsv", "a.html", "a.json"] {
        let no = b.to_bytes(name).expect_err(name);
        assert!(no.0.contains("password"), "{name}: {no}");
    }
    // Reading the cells is not saving them.
    assert!(b.to_csv().contains("East"));
}

#[test]
fn ink_is_drawn_rubbed_out_and_made_a_shape() {
    let mut b = sample();
    b.ink(&[[100.0, 100.0], [200.0, 100.0]], [255, 0, 0], 6.0)
        .unwrap();
    let line = b.objects().pop().unwrap();
    let p = b.draw_object(line.id, 1.0).unwrap();
    let red = count(&p, [255, 0, 0]);
    assert!((500..900).contains(&red), "{red}");
    assert!(!b.rub(150.0, 120.0, 10.0).unwrap());
    assert!(b.rub(150.0, 104.0, 10.0).unwrap());
    assert!(b.objects().is_empty());
    let square: Vec<[f32; 2]> = [[0, 0], [80, 0], [80, 80], [0, 80], [0, 0]]
        .windows(2)
        .flat_map(|w| {
            (0..10).map(move |i| {
                let at = |k: usize| (w[0][k] * (10 - i) + w[1][k] * i) as f32 / 10.0 + 50.0;
                [at(0), at(1)]
            })
        })
        .chain([[50.0, 50.0]])
        .collect();
    b.ink(&square, [0, 0, 255], 2.0).unwrap();
    play(&mut b, "draw.inkToShape").unwrap();
    assert_eq!(b.objects().pop().unwrap().name, "Shape");
}

#[test]
fn files_come_in_and_objects_line_up() {
    let dir = std::env::temp_dir().join(format!("hc-book-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let csv = dir.join("a.csv");
    std::fs::write(&csv, "Name,Age\nمنى,30\n").unwrap();
    let mut b = sample();
    play(&mut b, &format!("data.fromTextCsv path={}", csv.display())).unwrap();
    assert_eq!(b.shown(1, 0), "منى");
    play(&mut b, &format!("data.getData path={}", csv.display())).unwrap();
    assert_eq!(b.tabs().len(), 3);
    let png = dir.join("a.png");
    let mut data = Vec::new();
    image::RgbImage::from_pixel(8, 4, image::Rgb([255, 0, 0]))
        .write_to(
            &mut std::io::Cursor::new(&mut data),
            image::ImageFormat::Png,
        )
        .unwrap();
    std::fs::write(&png, &data).unwrap();
    for at in ["B2", "D9"] {
        let line = format!(
            "insert.picture base64={}; at={at}; width=80; height=40",
            png.display()
        );
        play(&mut b, &line).unwrap();
    }
    let all = b.objects();
    let p = b.draw_object(all[0].id, 1.0).unwrap();
    assert!(count(&p, [255, 0, 0]) > 3000);
    let ids = format!("{}: a / {}: b", all[0].id, all[1].id);
    play(&mut b, &format!("arrange.align ids={ids}; align=left")).unwrap();
    let all = b.objects();
    assert_eq!(all[0].rect[0], all[1].rect[0]);
    play(&mut b, &format!("arrange.group ids={ids}")).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_sheet_prints_and_tells_its_links_and_notes() {
    let mut b = sample();
    let pdf = b.to_pdf().unwrap();
    assert!(pdf.starts_with(b"%PDF"));
    b.pick(0, 0);
    b.act("link:https://example.org").unwrap();
    assert_eq!(b.link(0, 0), Some(("https://example.org".into(), true)));
    assert_eq!(b.link(1, 1), None);
    b.pick(1, 0);
    b.act("comment:Check this").unwrap();
    assert_eq!(b.comments()[0].0, (1, 0));
    assert!(Book::by_hand("draw.pen") && !Book::by_hand("home.bold"));
}

#[test]
fn formulas_saved_without_results_are_worked_out() {
    let mut wb = Workbook::new();
    let sheet = Arc::make_mut(&mut wb.sheets[0]);
    let formula = gridcraft_model::Formula::new("1+2");
    sheet
        .cells
        .set(CellRef::new(0, 0), gridcraft_model::Cell::formula(formula));
    let bytes = io::save_bytes(&wb, "a.xlsx").unwrap();
    let b = Book::open("a.xlsx", &bytes, None).unwrap();
    assert_eq!(b.shown(0, 0), "3");
    assert!(!b.changed());
}

/// What a file of these fields looks like after it is opened and saved.
fn through(csv: &str) -> String {
    let b = Book::open("a.csv", csv.as_bytes(), None).unwrap();
    String::from_utf8(b.to_bytes("a.csv").unwrap()).unwrap()
}

#[test]
fn a_csv_file_is_saved_as_it_was() {
    let csv = "ID,Phone,Value,Date,Code\r\n\
        00123,01012345678,5.30,03/04/2026,3-4\r\n\
        29901011234567,+201012345678,140,25/12/2026,1E5\r\n\
        12345678901234567890,1012345678,\"1,234.50\",1/5/2026,1.2.3\r\n\
        2.10,TRUE,12.5%,2026-04-03,1/80\r\n\
        -0,007,0.000001,2026-4-3,=1+1\r\n";
    assert_eq!(through(csv), csv);
    let american = "Date\r\n12/25/2026\r\n3/4/2026\r\n";
    assert_eq!(through(american), american);
    // The values can still be worked with.
    let mut b = Book::open("a.csv", csv.as_bytes(), None).unwrap();
    b.set(7, 0, "=C2+C3").unwrap();
    assert_eq!(b.text(7, 0), "145.3");
    b.set(7, 1, "=MONTH(D2)").unwrap();
    assert_eq!(b.text(7, 1), "4");
    assert_eq!(b.shown(2, 0), "29901011234567", "no E+13 on the screen");
}

#[test]
fn csv_marks_and_old_arabic_are_kept_readable() {
    assert_eq!(through("\u{feff}a\r\n"), "\u{feff}a\r\n");
    assert_eq!(through("نعم\r\n"), "نعم\r\n");
    // Windows-1256: نعم
    let b = Book::open("a.csv", b"\xE4\xDA\xE3\r\n", None).unwrap();
    assert_eq!(b.shown(0, 0), "نعم");
    assert!(b.view().rtl);
    // A new file says that it is Unicode, or Excel shows it garbled.
    let mut b = Book::blank(true);
    b.set(0, 0, "نعم").unwrap();
    assert!(b.to_bytes("a.csv").unwrap().starts_with(b"\xEF\xBB\xBF"));
}

#[test]
fn typed_dates_show_their_month_in_letters() {
    let mut b = Book::blank(false);
    for (typed, shown) in [
        ("3/4/2026", "3 Apr 2026"),
        ("25/12/2026", "25 Dec 2026"),
        ("٣/٤/٢٠٢٦", "3 Apr 2026"),
        ("3/4/2026 10:30", "3 Apr 2026 10:30"),
        ("3-4", "3-4"),
        ("01012345678", "01012345678"),
        ("29901011234567", "29901011234567"),
    ] {
        b.pick(0, 0);
        b.act("clear").unwrap();
        b.act("clear-looks").unwrap();
        b.enter(typed).unwrap();
        assert_eq!(b.shown(0, 0), shown);
    }
    b.set(1, 0, "١٢٣").unwrap();
    b.set(2, 0, "=A2+1").unwrap();
    assert_eq!(b.shown(2, 0), "124");
    // Typing a date is one step to undo.
    b.set(3, 0, "3/4/2026").unwrap();
    b.act("undo").unwrap();
    assert!(b.is_empty(3, 0));
    b.act("redo").unwrap();
    // Opening the cell and leaving it changes nothing.
    b.pick(3, 0);
    let entry = b.entry();
    b.enter(&entry).unwrap();
    assert_eq!(b.shown(3, 0), "3 Apr 2026");
    // Pasted from elsewhere.
    b.paste_text(block("C1"), "3/4/2026\t00123\n1\t2\n")
        .unwrap();
    assert_eq!(b.shown(0, 3), "00123");
    b.set(5, 0, "=MONTH(C1)").unwrap();
    assert_eq!(b.shown(5, 0), "4");
}

#[test]
fn formulas_the_old_engine_left_blank_are_worked_out() {
    let mut b = Book::blank(false);
    for (i, f) in [
        "=DATEDIF(DATE(1990,1,1),DATE(2026,1,1),\"y\")",
        "=LARGE({3,1,2},1)",
        "=WEEKDAY(DATE(2026,1,1))",
        "=SWITCH(2,1,\"a\",2,\"b\")",
    ]
    .iter()
    .enumerate()
    {
        b.set(i as u32, 0, f).unwrap();
    }
    let got: Vec<String> = (0..4).map(|r| b.text(r, 0)).collect();
    assert_eq!(got, ["36", "3", "5", "b"]);
}

#[test]
fn tables_become_sheets_with_their_codes_unharmed() {
    let rows = vec![
        vec!["Na".to_string(), "140".into(), "00123".into()],
        vec![
            "K".to_string(),
            "4.50".into(),
            "12345678901234567890".into(),
        ],
    ];
    let table = |name: &str| Table {
        name: name.into(),
        rtl: false,
        rows: rows.clone(),
    };
    let long = "A name much longer than a sheet may have";
    let b = Book::from_tables(&[table(long), table(long), table("a/b")]);
    let names: Vec<String> = b.tabs().into_iter().map(|t| t.name).collect();
    assert_eq!(names[0].chars().count(), 31);
    assert!(names[1].ends_with(" 2") && names[2] == "a b", "{names:?}");
    let mut b = Book::open("t.xlsx", &b.to_bytes("t.xlsx").unwrap(), None).unwrap();
    assert_eq!(b.text(1, 2), "12345678901234567890");
    assert_eq!(
        (b.text(0, 2), b.text(1, 1)),
        ("00123".into(), "4.50".into())
    );
    b.set(2, 1, "=SUM(B1:B2)").unwrap();
    assert_eq!(b.text(2, 1), "144.5");
}

#[test]
fn printed_sheets_hold_every_letter_and_digit() {
    let mut b = Book::blank(true);
    for (c, text) in ["النتيجة", "≥ 5.3 µg", "29901011234567", "25/12/2026"]
        .iter()
        .enumerate()
    {
        b.set(0, c as u32, text).unwrap();
    }
    // An ID as other programs save it: a plain number in a narrow column.
    b.set(1, 2, "29901011234567").unwrap();
    b.act("format:General").unwrap();
    b.set_width(2, 30.0).unwrap();
    b.set_width(3, 30.0).unwrap();
    let before = b.revision();
    let pdf = b.to_pdf().unwrap();
    assert_eq!(b.revision(), before, "printing changes nothing");
    // Its fonts are in the file: nothing depends on the reader's computer.
    let raw = String::from_utf8_lossy(&pdf).into_owned();
    assert!(raw.contains("/Type3") && !raw.contains("STSong"));
    assert!(hc_pdf::available(), "PDFium not found; set HC_PDFIUM_DIR");
    let doc = hc_pdf::Document::from_bytes(pdf).unwrap();
    let text = doc.page_text(1).unwrap();
    assert!(!text.contains('#') && !text.contains("E+"), "{text}");
    assert_eq!(text.matches("29901011234567").count(), 2, "{text}");
    assert!(text.contains('≥') && text.contains("25 Dec 2026"), "{text}");
}

#[test]
fn what_a_step_deletes_is_known_before() {
    let mut b = sample();
    b.pick_area(block("A2:C3"));
    let names = |lost: Vec<Lost>| lost.into_iter().map(|l| l.0).collect::<Vec<_>>();
    assert_eq!(
        names(b.act_deletes("merge")),
        ["B2", "C2", "A3", "B3", "C3"]
    );
    assert_eq!(
        names(b.tool_deletes("home.mergeAcross", &[])),
        ["B2", "C2", "B3", "C3"]
    );
    let given = [("range".to_string(), "C2:D2".to_string())];
    assert_eq!(
        b.tool_deletes("home.mergeCells", &given),
        [("D2".to_string(), "4".to_string())]
    );
    assert!(b.act_deletes("bold").is_empty());
    // One down: the cells it leaves do not count.
    assert_eq!(names(b.move_deletes(2, 0)), ["A4", "B4", "C4"]);
    assert!(b.move_deletes(20, 0).is_empty());
    b.act("merge").unwrap();
    assert!(b.act_deletes("merge").is_empty());
}

#[test]
fn a_filter_keeps_what_another_one_hides() {
    let mut b = sample();
    b.pick(0, 0);
    let mut regions = b.filter_values();
    assert_eq!(regions.len(), 3);
    regions.iter_mut().for_each(|v| v.on = v.text == "East");
    b.filter_marked(&regions).unwrap();
    assert!(b.height(1) > 0.0 && b.height(2) == 0.0 && b.height(4) == 0.0);
    // Sales now: only those of East are listed.
    b.pick(0, 2);
    let mut sales = b.filter_values();
    let texts: Vec<&str> = sales.iter().map(|v| v.text.as_str()).collect();
    assert_eq!(texts, ["10", "30"]);
    sales[0].on = false;
    b.filter_marked(&sales).unwrap();
    assert!(b.height(1) == 0.0 && b.height(3) > 0.0);
    // Without the first filter the rows of West and North show, for
    // their sales were never unmarked.
    b.pick(0, 0);
    let mut regions = b.filter_values();
    regions.iter_mut().for_each(|v| v.on = true);
    b.filter_marked(&regions).unwrap();
    assert!(b.height(2) > 0.0 && b.height(4) > 0.0 && b.height(1) == 0.0);
}

#[test]
fn a_long_column_is_listed_whole() {
    let text: String = (0..1500).map(|i| format!("row {i}\n")).collect();
    let b = Book::open("long.csv", format!("Name\n{text}").as_bytes(), None).unwrap();
    assert_eq!(b.filter_values().len(), 1500);
}

#[test]
fn todays_date_and_the_time_are_values_that_stay() {
    let mut b = Book::blank(false);
    b.pick(0, 0);
    b.act("today").unwrap();
    let year = chrono::Local::now().format("%Y").to_string();
    assert!(b.text(0, 0).ends_with(&year), "{}", b.text(0, 0));
    assert!(!b.typed(0, 0).starts_with('='));
    b.pick(1, 0);
    b.act("now").unwrap();
    assert!(b.text(1, 0).contains(':'), "{}", b.text(1, 0));
}

#[test]
fn an_svg_picture_goes_on_the_sheet() {
    let mut b = Book::blank(false);
    b.add_picture(crate::svg::tests::RED).unwrap();
    let all = b.objects();
    assert_eq!((all[0].rect[2], all[0].rect[3]), (96.0, 48.0));
    let p = b.draw_object(all[0].id, 1.0).unwrap();
    assert!(count(&p, [0xC0, 0, 0]) > 2000);
    // By the tool, with one side given.
    let file = std::env::temp_dir().join(format!("hc-sheet-{}.svg", std::process::id()));
    std::fs::write(&file, crate::svg::tests::RED).unwrap();
    let line = format!("insert.picture base64={}; width=48", file.display());
    play(&mut b, &line).unwrap();
    std::fs::remove_file(&file).ok();
    let last = b.objects().pop().unwrap();
    assert_eq!((last.rect[2], last.rect[3]), (48.0, 24.0));
}

/// What FILTERXML shows for an expression, one line for each cell it fills.
fn picked(xml: &str, path: &str) -> String {
    let mut b = Book::blank(false);
    b.pick(0, 0);
    b.enter(xml).unwrap();
    b.pick(0, 1);
    b.enter(path).unwrap();
    b.pick(0, 2);
    b.enter("=FILTERXML(A1,B1)").unwrap();
    (0..12)
        .map(|r| b.shown(r, 2))
        .take_while(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join("|")
}

#[test]
fn filterxml_finds_what_a_path_names() {
    let xml = r#"<shop xmlns:x="urn:x" city="Cairo">
        <item kind="fruit" n="1"><name>Apple</name><price>3.50</price></item>
        <item kind="fruit" n="2"><name>موز</name><price>12</price></item>
        <item kind="bread" n="3"><name>Loaf</name><price>007</price><x:tag>own</x:tag></item>
        <!--closed--></shop>"#;
    for (path, wanted) in [
        ("//name", "Apple|موز|Loaf"),
        ("/shop/item[2]/name", "موز"),
        ("//price", "3.5|12|7"),
        ("//item[@kind='fruit'][last()]/@n", "2"),
        ("//item[price > 5]/name", "موز|Loaf"),
        ("//item[price>5 and not(@kind = \"bread\")]/name", "موز"),
        ("/shop/@city", "Cairo"),
        ("//item[position() mod 2 = 1]/name/text()", "Apple|Loaf"),
        ("//name[contains(., 'oa')]/..//price", "7"),
        (
            "//item[starts-with(name,'A')]/following-sibling::*[1]/name",
            "موز",
        ),
        ("//item[3]/preceding-sibling::item[1]/name", "موز"),
        ("//price[. = 12]/ancestor::item/@n", "2"),
        ("//item[1]/name | //item[3]/price", "Apple|7"),
        ("(//name)[last()]", "Loaf"),
        ("//x:tag", "own"),
        ("//*[local-name()='tag']", "own"),
        ("//comment()", "closed"),
        ("//item[string-length(name) = 3]/name", "موز"),
        ("//item[price = sum(//price) - 15.5]/name", "Loaf"),
        ("//item[translate(name, 'APLE', 'aple')='apple']/@n", "1"),
        ("//item[substring(name, 2, 3) = 'oaf']/@n", "3"),
        ("//item[count(preceding::item) = 1]/@n", "2"),
        ("//name[not(. = preceding::*)][2]", "#VALUE!"),
        // Not nodes, nothing found, and no XPath at all.
        ("count(//item)", "#VALUE!"),
        ("//none", "#VALUE!"),
        ("//item[", "#VALUE!"),
        ("//y:tag", "#VALUE!"),
        ("", "#VALUE!"),
    ] {
        assert_eq!(picked(xml, path), wanted, "{path}");
    }
    // The way people split a text with it.
    let mut b = Book::blank(false);
    b.pick(0, 0);
    b.enter("red,green,10").unwrap();
    b.pick(0, 1);
    b.enter(r#"=FILTERXML("<t><s>"&SUBSTITUTE(A1,",","</s><s>")&"</s></t>","//s")"#)
        .unwrap();
    assert_eq!(b.shown(0, 1), "red");
    assert_eq!(b.shown(1, 1), "green");
    assert_eq!(b.shown(2, 1), "10");
    let bytes = b.to_bytes("a.xlsx").unwrap();
    let mut again = Book::open("a.xlsx", &bytes, None).unwrap();
    again.pick(0, 0);
    again.enter("blue,7").unwrap();
    assert_eq!(again.shown(0, 1), "blue");
    assert_eq!(again.shown(1, 1), "7");
    assert_eq!(again.shown(2, 1), "", "the third cell is empty again");
}

#[test]
fn filterxml_reads_nothing_outside_and_stops_in_time() {
    for xml in [
        "not xml",
        "<a><b></a>",
        r#"<!DOCTYPE a [<!ENTITY e SYSTEM "file:///etc/passwd">]><a>&e;</a>"#,
    ] {
        assert_eq!(picked(xml, "//a"), "#VALUE!", "{xml}");
    }
    let deep = format!("{}1{}", "(".repeat(5000), ")".repeat(5000));
    assert_eq!(picked("<a/>", &deep), "#VALUE!");
    let long = format!("/a[1{}]", "+1".repeat(9000));
    assert_eq!(picked("<a/>", &long), "#VALUE!");
    // Each condition looks at every node again.
    let many = format!("<a>{}</a>", "<b/>".repeat(6000));
    let started = std::time::Instant::now();
    assert_eq!(picked(&many, "//b[//b[//b[//b]]]"), "#VALUE!");
    assert!(started.elapsed().as_secs() < 30);
}

#[test]
fn slicers_stay_in_the_file() {
    let mut b = sample();
    for line in [
        "@A1:D5",
        "insert.table header=yes; name=Sold",
        "insert.slicer column=Region; at=F2; columns=2",
        "insert.slicer column=Month; at=J2",
        "insert.slicer column=Region; at=N2",
        "slicer.toggle value=East",
    ] {
        play(&mut b, line).unwrap();
    }
    let bytes = b.to_bytes("a.xlsx").unwrap();
    let mut again = Book::open("a.xlsx", &bytes, None).unwrap();
    let (old, new) = (&b.sheet().slicers, &again.sheet().slicers);
    assert_eq!(new.len(), 3);
    for (o, n) in old.iter().zip(new) {
        assert_eq!((&o.table, &o.column), (&n.table, &n.column));
        assert_eq!((&o.caption, o.columns), (&n.caption, n.columns));
        let (o, n) = (o.anchor, n.anchor);
        assert_eq!((o.cell, o.mode), (n.cell, n.mode));
        for (o, n) in [(o.dx, n.dx), (o.width, n.width), (o.height, n.height)] {
            assert!((o - n).abs() < 0.1, "{o} {n}");
        }
    }
    assert_eq!(new[2].selected, Some(vec!["East".to_string()]));
    assert!(again.sheet().shapes.is_empty(), "no stand-ins beside them");
    assert_eq!(again.wb().names.len(), 0, "no names of caches");
    assert_eq!(again.height(2), 0.0, "West is out of view");
    // They still work, and a second saving gives the same.
    play(&mut again, "#slicer").unwrap();
    play(&mut again, "slicer.clear").unwrap();
    assert!(again.height(2) > 0.0);
    let twice = again.to_bytes("a.xlsx").unwrap();
    let thrice = Book::open("a.xlsx", &twice, None).unwrap();
    assert_eq!(thrice.sheet().slicers.len(), 3);
    // One that was taken away is gone, with its name.
    play(&mut again, "#slicer").unwrap();
    for _ in 0..3 {
        play(&mut again, "slicer.delete").unwrap();
    }
    let none = again.to_bytes("a.xlsx").unwrap();
    let package = crate::package::Package::read(&none).unwrap();
    assert!(!package.names().any(|n| n.contains("licer")));
    // Beside a chart, on another sheet, in a file with a password.
    play(&mut b, "@A1:C5").unwrap();
    play(&mut b, "insert.chart type=column; at=F15").unwrap();
    b.set_password(Some("s3cret"));
    let locked = b.to_bytes("a.xlsx").unwrap();
    let open = Book::open("a.xlsx", &locked, Some("s3cret")).unwrap();
    assert_eq!(open.sheet().slicers.len(), 3);
    assert_eq!(open.sheet().charts.len(), 1);
}

/// A year of sales, two in each month, with a PivotTable of them by region
/// at H4.
fn year() -> Book {
    let mut b = Book::blank(false);
    let row = |b: &mut Book, r: u32, cells: [&str; 3]| {
        for (c, text) in cells.iter().enumerate() {
            b.pick(r, c as u32);
            b.enter(text).unwrap();
        }
    };
    row(&mut b, 0, ["Date", "Region", "Sales"]);
    for m in 1..=12u32 {
        let (east, west) = (format!("2026-{m:02}-05"), format!("2026-{m:02}-20"));
        row(&mut b, m * 2 - 1, [&east, "East", "1"]);
        row(&mut b, m * 2, [&west, "West", "100"]);
    }
    play(&mut b, "@A1:C25").unwrap();
    play(
        &mut b,
        "insert.pivotTable rows=Region; values=Sales; destination=H4",
    )
    .unwrap();
    play(&mut b, "@H4").unwrap();
    b
}

/// The value beside a label of the report.
fn beside(b: &Book, label: &str) -> String {
    (0..40)
        .find(|r| b.shown(*r, 7) == label)
        .map_or_else(String::new, |r| b.shown(r, 8))
}

#[test]
fn slicers_filter_a_pivot_table() {
    let mut b = year();
    assert_eq!(beside(&b, "Grand Total"), "1212");
    assert_eq!(b.choices("pivot.insertSlicer", "field").len(), 3);
    assert_eq!(b.choices("pivot.insertTimeline", "field"), ["Date"]);
    play(&mut b, "pivot.insertSlicer field=region").unwrap();
    let slicer = b.chosen().unwrap();
    assert_eq!((slicer.kind, &*slicer.name), ("slicer", "Slicer, Region"));
    assert!(b.passing_tabs().contains(&"Slicer"));
    // By hand: the second button is West.
    assert!(b.press(slicer.id, 20.0, 32.0 + 26.0 + 5.0).unwrap());
    assert_eq!(beside(&b, "Grand Total"), "1200");
    assert_eq!(beside(&b, "East"), "");
    // Again: all of them. Then by its tools.
    assert!(b.press(slicer.id, 20.0, 32.0 + 26.0 + 5.0).unwrap());
    assert_eq!(beside(&b, "Grand Total"), "1212");
    play(&mut b, "slicer.toggle value=East").unwrap();
    assert_eq!(beside(&b, "Grand Total"), "12");
    b.act("undo").unwrap();
    assert_eq!(beside(&b, "Grand Total"), "1212");
    b.act("redo").unwrap();
    play(&mut b, "slicer.toggle value=West; multi=yes").unwrap();
    assert_eq!(beside(&b, "Grand Total"), "1212");
    assert!(play(&mut b, "slicer.toggle value=South").is_err());
    assert!(b.draw_object(slicer.id, 1.0).is_some());
    // It moves and goes like any other thing on the sheet.
    b.place(slicer.id, [30.0, 40.0, 150.0, 90.0]).unwrap();
    assert_eq!(b.chosen().unwrap().rect, [30.0, 40.0, 150.0, 90.0]);
    play(&mut b, "slicer.delete").unwrap();
    assert!(b.objects().is_empty());
    assert!(play(&mut b, "pivot.insertSlicer field=Nothing").is_err());
}

#[test]
fn timelines_filter_a_pivot_table() {
    let mut b = year();
    assert!(play(&mut b, "timeline.period from=2026-03-01").is_err());
    assert!(play(&mut b, "pivot.insertTimeline field=Region").is_err());
    play(&mut b, "pivot.insertTimeline field=Date").unwrap();
    let id = b.chosen().unwrap().id;
    play(&mut b, "timeline.period from=2026-03-01; to=2026-05-10").unwrap();
    assert_eq!(
        (beside(&b, "East"), beside(&b, "West")),
        ("3".into(), "200".into())
    );
    assert_eq!(b.now("timeline.period", "from"), "2026-03-01");
    assert_eq!(b.now("timeline.period", "to"), "2026-05-10");
    b.act("undo").unwrap();
    assert_eq!(beside(&b, "Grand Total"), "1212");
    assert_eq!(b.now("timeline.period", "from"), "");
    // By hand: February, then April for all between, then all again.
    let step = |i: f32| 22.0 + 48.0 * i + 10.0;
    assert!(b.press(id, step(1.0), 85.0).unwrap());
    assert_eq!(beside(&b, "Grand Total"), "101");
    assert!(b.press(id, step(3.0), 85.0).unwrap());
    assert_eq!(beside(&b, "Grand Total"), "303");
    assert_eq!(b.now("timeline.period", "to"), "2026-04-30");
    assert!(b.press(id, step(0.0), 85.0).unwrap());
    assert_eq!(beside(&b, "Grand Total"), "101");
    assert!(b.press(id, step(0.0), 85.0).unwrap());
    assert_eq!(beside(&b, "Grand Total"), "1212");
    // The arrow shows the second half of the year.
    assert!(!b.press(id, 5.0, 85.0).unwrap(), "nothing before January");
    assert!(b.press(id, step(6.0), 85.0).unwrap());
    assert!(b.press(id, step(5.0), 85.0).unwrap());
    assert_eq!(b.now("timeline.period", "from"), "2026-12-01");
    play(&mut b, "timeline.level level=quarters").unwrap();
    assert!(b.press(id, step(0.0), 85.0).unwrap());
    assert_eq!(b.now("timeline.period", "to"), "2026-03-31");
    assert!(b.draw_object(id, 1.0).is_some());
    // A day that comes later is let through when the report is worked out.
    b.pick(1, 2);
    b.enter("51").unwrap();
    b.pick(23, 0);
    b.enter("2026-02-11").unwrap();
    play(&mut b, "@H4").unwrap();
    play(&mut b, "pivot.refresh").unwrap();
    assert_eq!(beside(&b, "East"), "54");
    // No day in it at all: an empty report.
    play(&mut b, "timeline.period from=2030-01-01; to=2031-01-01").unwrap();
    assert_eq!(beside(&b, "East"), "");
    play(&mut b, "timeline.period").unwrap();
    assert_eq!(beside(&b, "West"), "1200");
    for wrong in [
        "from=2026-02-31",
        "from=soon",
        "from=2026-05-01; to=2026-04-01",
    ] {
        assert!(
            play(&mut b, &format!("timeline.period {wrong}")).is_err(),
            "{wrong}"
        );
    }
}

#[test]
fn slicers_and_timelines_of_pivot_tables_stay_in_the_file() {
    let part = |bytes: &[u8], name: &str| {
        let package = crate::package::Package::read(bytes).unwrap();
        package.text(name).unwrap_or_default()
    };
    let mut b = year();
    for line in [
        "pivot.insertSlicer field=Region; columns=2",
        "pivot.insertTimeline field=Date",
        "timeline.period from=2026-03-01; to=2026-05-10",
        "slicer.toggle value=x",
    ] {
        play(&mut b, line).ok();
    }
    let slicer = b.objects()[0].id;
    b.choose(Some(slicer));
    play(&mut b, "slicer.toggle value=West").unwrap();
    assert_eq!(beside(&b, "Grand Total"), "200");
    let bytes = b.to_bytes("a.xlsx").unwrap();
    // The period is a filter of its own, and has no row above the report.
    let table = part(&bytes, "xl/pivotTables/pivotTable1.xml");
    assert!(table.contains("type=\"dateBetween\""), "{table}");
    assert!(!table.contains("pageField"), "{table}");
    assert!(table.contains("<location ref=\"H4:I6\""), "{table}");
    let cache = part(&bytes, "xl/pivotCache/pivotCacheDefinition1.xml");
    assert!(cache.contains("<d v=\"2026-01-05T00:00:00\"/>"), "{cache}");
    // Both are there again, set as they were, and still work.
    let mut again = Book::open("a.xlsx", &bytes, None).unwrap();
    let names = |b: &Book| -> Vec<String> { b.objects().into_iter().map(|o| o.name).collect() };
    assert_eq!(names(&again), ["Slicer, Region", "Timeline, Date"]);
    for (a, b) in b.objects().iter().zip(again.objects()) {
        for (a, b) in a.rect.iter().zip(b.rect) {
            assert!((a - b).abs() < 1.0, "{a} {b}");
        }
    }
    assert!(again.wb().names.is_empty());
    assert_eq!(again.now("timeline.period", "to"), "2026-05-10");
    assert_eq!(beside(&again, "Grand Total"), "200");
    play(&mut again, "@H4").unwrap();
    play(&mut again, "pivot.refresh").unwrap();
    assert_eq!(beside(&again, "Grand Total"), "200");
    let id = again.objects()[0].id;
    again.choose(Some(id));
    play(&mut again, "slicer.clear").unwrap();
    assert_eq!(beside(&again, "Grand Total"), "203");
    let twice = again.to_bytes("a.xlsx").unwrap();
    let thrice = Book::open("a.xlsx", &twice, None).unwrap();
    assert_eq!(names(&thrice).len(), 2);
    assert_eq!(thrice.now("timeline.period", "from"), "2026-03-01");
    // Without them nothing of theirs is left.
    for id in again.objects().iter().map(|o| o.id).collect::<Vec<_>>() {
        again.remove(id).unwrap();
    }
    let none = again.to_bytes("a.xlsx").unwrap();
    let package = crate::package::Package::read(&none).unwrap();
    assert!(
        !package
            .names()
            .any(|n| n.contains("licer") || n.contains("imeline"))
    );
}

#[test]
fn a_field_beside_the_report_is_kept_as_the_file_has_it() {
    let mut b = year();
    play(&mut b, "pivot.insertSlicer field=Sales").unwrap();
    play(&mut b, "slicer.toggle value=1").unwrap();
    assert_eq!(beside(&b, "Grand Total"), "12");
    // It has a row above the report here, and in the file.
    let bytes = b.to_bytes("a.xlsx").unwrap();
    let package = crate::package::Package::read(&bytes).unwrap();
    let table = package.text("xl/pivotTables/pivotTable1.xml").unwrap();
    assert!(table.contains("<pageField fld=\"2\" item=\"0\""), "{table}");
    let cache = package.text("xl/slicerCaches/slicerCache1.xml").unwrap();
    assert!(
        cache.contains("<i x=\"0\" s=\"1\"/><i x=\"1\"/>"),
        "{cache}"
    );
    let mut b = Book::open("a.xlsx", &bytes, None).unwrap();
    let id = b.objects()[0].id;
    b.choose(Some(id));
    play(&mut b, "slicer.toggle value=100").unwrap();
    assert_eq!(beside(&b, "Grand Total"), "1200");
    // Two more fields than there are rows for: the sheet makes room.
    play(&mut b, "pivot.insertTimeline field=Date").unwrap();
    play(&mut b, "timeline.period to=2026-01-31").unwrap();
    assert_eq!(beside(&b, "Grand Total"), "100");
    assert_eq!(beside(&b, "Sales"), "100");
}

#[test]
fn slicers_know_how_the_report_groups_dates() {
    let mut b = year();
    play(&mut b, "pivot.addField field=Date; area=rows").unwrap();
    play(&mut b, "pivot.group field=Date; by=quarters").unwrap();
    play(&mut b, "pivot.insertSlicer field=Date").unwrap();
    play(&mut b, "slicer.toggle value=Qtr2").unwrap();
    assert_eq!(beside(&b, "Grand Total"), "303");
    let bytes = b.to_bytes("a.xlsx").unwrap();
    let mut b = Book::open("a.xlsx", &bytes, None).unwrap();
    assert_eq!(b.objects()[0].name, "Slicer, Date");
    play(&mut b, "@H4").unwrap();
    play(&mut b, "pivot.refresh").unwrap();
    assert_eq!(beside(&b, "Grand Total"), "303");
    let id = b.objects()[0].id;
    b.choose(Some(id));
    play(&mut b, "slicer.clear").unwrap();
    // Whole quarters of one year can be told apart, parts of them cannot.
    play(&mut b, "pivot.insertTimeline field=Date").unwrap();
    play(&mut b, "timeline.period from=2026-04-01; to=2026-09-30").unwrap();
    assert_eq!(beside(&b, "Grand Total"), "606");
    let wrong = play(&mut b, "timeline.period from=2026-04-01; to=2026-05-31");
    assert!(wrong.unwrap_err().0.contains("cannot be told apart"));
    assert_eq!(b.now("timeline.period", "to"), "2026-09-30");
    let bytes = b.to_bytes("a.xlsx").unwrap();
    let b = Book::open("a.xlsx", &bytes, None).unwrap();
    assert_eq!(b.now("timeline.period", "to"), "2026-09-30");
}

#[test]
fn slicers_and_timelines_are_printed() {
    let mut b = year();
    let green = |b: &mut Book| {
        let pdf = b.to_pdf().unwrap();
        assert!(hc_pdf::available(), "PDFium not found; set HC_PDFIUM_DIR");
        let doc = hc_pdf::Document::from_bytes(pdf).unwrap();
        (1..=doc.page_count())
            .map(|i| {
                let page = doc.render(i, 800).unwrap();
                let dots = page
                    .rgba
                    .chunks_exact(4)
                    .map(|p| [p[0], p[1], p[2]].map(i32::from));
                dots.filter(|[r, g, b]| g - r > 60 && g - b > 40).count()
            })
            .sum::<usize>()
    };
    let before = green(&mut b);
    play(&mut b, "pivot.insertSlicer field=Region").unwrap();
    let one = green(&mut b);
    play(&mut b, "pivot.insertTimeline field=Date").unwrap();
    let both = green(&mut b);
    assert!(
        one > before + 500 && both > one + 500,
        "{before} {one} {both}"
    );
    assert_eq!(b.objects().len(), 2);
}
