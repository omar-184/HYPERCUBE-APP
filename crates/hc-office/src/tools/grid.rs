//! The Excel engine's tools: what their forms ask where the engine's own
//! lines say too little or want a structure, and what is kept out of the
//! panel, with the reason.

use serde_json::{Map, Value, json};

use super::{LeftOut, Why};

/// Number formats that have a name.
pub const FORMATS: [&str; 11] = [
    "General",
    "Number",
    "Currency",
    "Accounting",
    "Short Date",
    "Long Date",
    "Time",
    "Percentage",
    "Fraction",
    "Scientific",
    "Text",
];

/// Forms in place of the engine's lines, in the same words. What follows
/// ` = ` is shown as an example. A name with dots goes inside the ones
/// before them; [`assemble`] does the rest.
pub(crate) const FORMS: &[(&str, &str)] = &[
    // The home tab.
    ("range.fill", "{input: text}"),
    (
        "edit.goTo",
        "{reference?: text = Sheet2!A1:C3, list?: bool}",
    ),
    (
        "edit.goToSpecial",
        "{kind: blanks|constants|formulas|comments|lastCell|currentRegion|currentArray|visible|conditionalFormats|dataValidation|errors|numbers|text}",
    ),
    (
        "edit.pasteSpecial",
        "{what: all|formulas|values|formats|comments|validation|allExceptBorders|columnWidths|formulasAndNumberFormats|valuesAndNumberFormats, operation?: none|add|subtract|multiply|divide, skipBlanks?: bool, transpose?: bool, link?: bool}",
    ),
    (
        "edit.autoFill",
        "{source: text = A1:A2, target: text = A1:A10, mode?: series|alternate|copy|formats|values|extend|days|weekdays|months|years|linearTrend|growthTrend}",
    ),
    (
        "edit.fillSeries",
        "{direction?: columns|rows, type?: linear|growth|date|autofill, step?: number, stop?: number, dateUnit?: day|weekday|month|year}",
    ),
    (
        "edit.find",
        "{what: text, matchCase?: bool, wholeCell?: bool, lookIn?: formulas|values, byColumns?: bool, all?: bool, within?: sheet|workbook|selection}",
    ),
    (
        "edit.replace",
        "{what: text, with: text, matchCase?: bool, wholeCell?: bool, within?: sheet|workbook|selection}",
    ),
    ("edit.formatPainter", "{apply?: text = C3:D4, exact?: bool}"),
    ("home.italic", "{on?: bool}"),
    ("home.strikethrough", "{on?: bool}"),
    ("home.superscript", "{on?: bool}"),
    ("home.subscript", "{on?: bool}"),
    (
        "home.borders",
        "{preset: bottom|top|left|right|none|all|outside|thickOutside|thickBottom|doubleBottom|topBottom|topThickBottom|topDoubleBottom|insideHorizontal|insideVertical|inside|diagonalDown|diagonalUp, style?: thin|medium|thick|dashed|dotted|double|hair, color?: color}",
    ),
    (
        "home.drawBorder",
        "{range: text = B2:D9, edge: top|bottom|left|right|grid, style?: thin|medium|thick|dashed|dotted|double|hair, color?: color}",
    ),
    (
        "home.formatCells",
        "{style.font.name?: text, style.font.size?: number, style.font.bold?: bool, style.font.italic?: bool, style.font.underline?: None|Single|Double|SingleAccounting|DoubleAccounting, style.font.strike?: bool, style.font.color?: color, style.fill.fg?: color, style.fill.bg?: color, style.fill.pattern?: Solid|Gray75|Gray50|Gray25|Gray125|Gray0625|DarkHorizontal|DarkVertical|DarkDown|DarkUp|DarkGrid|DarkTrellis|LightHorizontal|LightVertical|LightDown|LightUp|LightGrid|LightTrellis|None, style.align.h?: General|Left|Center|Right|Fill|Justify|CenterAcross|Distributed, style.align.v?: Top|Center|Bottom|Justify|Distributed, style.align.wrap?: bool, style.align.shrink?: bool, style.align.indent?: number, style.align.rotation?: number = -90 to 90, style.align.readingOrder?: Context|LeftToRight|RightToLeft, style.numFmt?: text = #,##0.00, style.protection.locked?: bool, style.protection.hidden?: bool}",
    ),
    ("home.wrapText", "{on?: bool}"),
    ("home.shrinkToFit", "{on?: bool}"),
    (
        "home.orientation",
        "{angle?: number = -90 to 90, way?: vertical|counterclockwise|clockwise|up|down}",
    ),
    (
        "home.numberFormat",
        "{format?: General|Number|Currency|Accounting|Short Date|Long Date|Time|Percentage|Fraction|Scientific|Text, code?: text = #,##0.00}",
    ),
    ("home.accounting", "{symbol?: text = $}"),
    ("home.rowHeight", "{rows?: text = 2:5, points?: number}"),
    ("home.columnWidth", "{cols?: text = B:D, chars?: number}"),
    ("home.autofitRowHeight", "{rows?: text = 2:5}"),
    ("home.autofitColumnWidth", "{cols?: text = B:D}"),
    ("home.hideRows", "{rows?: text = 2:5}"),
    ("home.hideColumns", "{cols?: text = B:D}"),
    ("home.unhideRows", "{rows?: text = 2:5}"),
    ("home.unhideColumns", "{cols?: text = B:D}"),
    ("home.lockCell", "{on?: bool}"),
    ("home.insertRows", "{rows?: text = 3:5, count?: number}"),
    ("home.insertColumns", "{cols?: text = B:C}"),
    ("home.deleteRows", "{rows?: text = 3:5}"),
    ("home.deleteColumns", "{cols?: text = B:C}"),
    ("sheet.moveColumns", "{cols?: text = B:C, before: place}"),
    (
        "home.insertCopiedCells",
        "{at?: text = B3, shift?: down|right}",
    ),
    ("home.insertSheet", "{name?: text, before?: place}"),
    ("home.deleteSheet", "{sheet?: text}"),
    ("sheet.rename", "{sheet?: text, name: text}"),
    ("sheet.move", "{sheet?: text, to: place, copy?: bool}"),
    ("sheet.hide", "{sheet?: text}"),
    ("home.formatAsTable", "{style: text, header?: bool}"),
    ("home.newCellStyle", "{name: text, fromCell?: text = A1}"),
    (
        "home.conditionalFormat",
        "{rule.type: cellIs|expression|containsText|beginsWith|endsWith|blanks|noBlanks|errors|noErrors|duplicate|unique|top10|aboveAverage|timePeriod|colorScale|dataBar|iconSet, rule.operator?: greater|less|between|notBetween|equal|notEqual|greaterOrEqual|lessOrEqual, rule.value?: text, rule.value2?: text, rule.formula?: text = =$B2>10, rule.text?: text, rule.rank?: number, rule.bottom?: bool, rule.percent?: bool, rule.below?: bool, rule.period?: today|yesterday|tomorrow|last7Days|lastWeek|thisWeek|nextWeek|lastMonth|thisMonth|nextMonth, rule.preset?: lightRedFill|redText|yellowFill|greenFill|redBorder, rule.fill?: color, rule.ink?: color, rule.bold?: bool, rule.color?: color, rule.low?: color, rule.middle?: color, rule.high?: color, rule.set?: 3Arrows|3ArrowsGray|3Flags|3TrafficLights1|3TrafficLights2|3Signs|3Symbols|3Symbols2|4Arrows|4ArrowsGray|4RedToBlack|4Rating|4TrafficLights|5Arrows|5ArrowsGray|5Rating|5Quarters, rule.reverse?: bool}",
    ),
    ("home.clearRules", "{sheet?: bool}"),
    (
        "home.manageRules",
        "{delete?: place, moveUp?: place, moveDown?: place}",
    ),
    // Tables.
    ("insert.table", "{header?: bool, style?: text, name?: text}"),
    ("table.bandedRows", "{on?: bool}"),
    ("table.bandedColumns", "{on?: bool}"),
    ("table.headerRow", "{on?: bool}"),
    ("table.firstColumn", "{on?: bool}"),
    ("table.lastColumn", "{on?: bool}"),
    (
        "table.totalFunction",
        "{column: text, function: sum|average|count|countNums|max|min|stdDev|var|none}",
    ),
    ("table.resize", "{range: text = A1:F20}"),
    ("table.removeDuplicates", "{columns?: lines = A}"),
    // Charts.
    (
        "insert.chart",
        "{type?: column|bar|line|pie|doughnut|area|scatter|bubble|radar|combo|histogram|pareto|waterfall|funnel|treemap|sunburst|boxWhisker|stock, subtype?: clustered|stacked|stacked100|markers|stacked100Markers, title?: text, at?: text = H2, width?: number, height?: number}",
    ),
    (
        "insert.recommendedCharts",
        "{type?: column|bar|line|pie|doughnut|area|scatter|bubble|radar|combo|histogram|pareto|waterfall|funnel|treemap|sunburst|boxWhisker|stock, subtype?: clustered|stacked|stacked100|markers|stacked100Markers}",
    ),
    (
        "chart.set",
        "{type?: column|bar|line|pie|doughnut|area|scatter|bubble|radar|combo|histogram|pareto|waterfall|funnel|treemap|sunburst|boxWhisker|stock, subtype?: clustered|stacked|stacked100|markers|stacked100Markers, title?: text, legend?: none|bottom|top|left|right, dataLabels?: bool, gridlines?: bool, dataTable?: bool, dataTableKeys?: bool, dataTableHorizontalBorder?: bool, dataTableVerticalBorder?: bool, dataTableOutline?: bool, quartiles?: exclusive|inclusive, style?: number, holeSize?: number = 10 to 90, firstSliceAngle?: number = 0 to 360, xTitle?: text, yTitle?: text}",
    ),
    (
        "chart.addElement",
        "{element: title|legend|dataLabels|dataTable|gridlines|axisTitles|smooth|trendline, on?: bool, position?: bottom|top|left|right, dataTableKeys?: bool, dataTableHorizontalBorder?: bool, dataTableVerticalBorder?: bool, dataTableOutline?: bool, series?: place, type?: linear|exponential|linearForecast|movingAverage|logarithmic|power|polynomial, order?: number = 2 to 6, period?: number = 2 to 255, forward?: number, backward?: number, displayEquation?: bool, displayRSquared?: bool}",
    ),
    ("chart.quickLayout", "{layout: 1|2|3|4|5|6}"),
    (
        "chart.changeColors",
        "{palette?: colorful|monochrome|accent1|accent2|accent3|accent4|accent5|accent6, colors?: lines}",
    ),
    (
        "chart.selectData",
        "{range?: text = Sheet1!A1:D7, byRows?: bool, categories?: text = Sheet1!A2:A7, removeSeries?: places}",
    ),
    (
        "chart.setScatterSeriesX",
        "{series: place, xRange: text = A2:A9}",
    ),
    ("chart.setValuesRange", "{range: text = B2:C9}"),
    (
        "chart.changeType",
        "{type: column|bar|line|pie|doughnut|area|scatter|bubble|radar|combo|histogram|pareto|waterfall|funnel|treemap|sunburst|boxWhisker|stock, subtype?: clustered|stacked|stacked100|markers|stacked100Markers}",
    ),
    ("chart.move", "{sheet?: text, at?: text = B2}"),
    ("chart.formatSelection", "{series?: place, color?: color}"),
    ("chart.shapeFill", "{series?: place, color: color}"),
    ("chart.shapeOutline", "{color: color}"),
    (
        "insert.pivotChart",
        "{pivot?: text, type?: column|bar|line|pie|area|doughnut|radar, subtype?: clustered|stacked|stacked100|markers|stacked100Markers, title?: text, at?: text = H2, width?: number, height?: number}",
    ),
    (
        "insert.sparkline",
        "{range: text = B2:M2, location: text = N2, type?: line|column|winLoss, markers?: bool}",
    ),
    // What lies over the sheet.
    (
        "insert.picture",
        "{base64: picture, at?: text = B2, width?: number, height?: number, alt?: text, mode?: moveOnly|moveAndSize|absolute, placement?: cell|overCells}",
    ),
    (
        "insert.shape",
        "{kind: rectangle|roundedRectangle|ellipse|triangle|line|arrow|textBox, at?: text = B2, width?: number, height?: number, text?: text, fill?: color, line?: color}",
    ),
    (
        "insert.icons",
        "{name: check|close|plus|minus|chart|line chart|pie chart|scatter|table|sum|filter|lock|comment|note|picture|book|folder|search|calculator|link|pen|share|settings|home|save|theme|shapes|text|trace|validation, at?: text = B2, size?: number, color?: color}",
    ),
    (
        "insert.textBox",
        "{at?: text = B2, width?: number, height?: number, text?: text}",
    ),
    ("shape.setText", "{id?: text, text: text}"),
    ("object.delete", "{id?: text}"),
    (
        "object.move",
        "{id?: text, at?: text = C3, dx?: number, dy?: number, width?: number, height?: number, rotation?: number = 0 to 360}",
    ),
    (
        "object.setAnchorMode",
        "{id?: text, mode: moveAndSize|moveOnly|absolute}",
    ),
    ("arrange.bringForward", "{id?: text, toFront?: bool}"),
    ("arrange.sendBackward", "{id?: text, toBack?: bool}"),
    (
        "arrange.align",
        "{ids: lines, align: left|center|right|top|middle|bottom}",
    ),
    ("arrange.group", "{ids: lines}"),
    ("arrange.rotate", "{id?: text}"),
    // On the sheet itself, by hand.
    ("draw.pen", "{color?: color, width?: number = 1 to 50}"),
    ("draw.eraser", "{}"),
    ("draw.inkToShape", "{id?: text}"),
    (
        "insert.wordArt",
        "{style?: Classic|Midnight|Sunrise|Lagoon|Ember|Mint Outline|Ink Stamp|Orchid|Graphite|Lime Pop, text?: text, at?: text = B2, width?: number, height?: number, fontSize?: number, bold?: bool, italic?: bool, fill?: color, outline?: color, outlineWidth?: number, shadow?: color}",
    ),
    (
        "wordArt.set",
        "{id?: text, style?: Classic|Midnight|Sunrise|Lagoon|Ember|Mint Outline|Ink Stamp|Orchid|Graphite|Lime Pop, text?: text, fontSize?: number, bold?: bool, italic?: bool, fill?: color, outline?: color, outlineWidth?: number, shadow?: color}",
    ),
    (
        "insert.equation",
        "{latex: text = \\frac{a}{b}, at?: text = B2, size?: number, color?: color}",
    ),
    ("equation.edit", "{id?: text, latex: text = \\frac{a}{b}}"),
    (
        "insert.button",
        "{at?: text = B2, width?: number, height?: number, text?: text, macro?: text, input?: text = B2:D9, output?: text = F2, command?: text}",
    ),
    (
        "insert.slider",
        "{at?: text = B2, width?: number, height?: number, link?: text = $B$1, min?: number, max?: number, step?: number, page?: number, value?: number, horizontal?: bool}",
    ),
    (
        "insert.spinButton",
        "{at?: text = B2, width?: number, height?: number, link?: text = $B$1, min?: number, max?: number, step?: number, value?: number}",
    ),
    (
        "control.format",
        "{id?: text, text?: text, name?: text, link?: text = $B$1, min?: number, max?: number, step?: number, page?: number, value?: number, horizontal?: bool, print?: bool, locked?: bool}",
    ),
    (
        "control.assign",
        "{id?: text, macro?: text, input?: text = B2:D9, output?: text = F2, command?: text, clear?: bool}",
    ),
    ("control.setValue", "{id?: text, value: number}"),
    (
        "insert.link",
        "{target?: text = https://…, text?: text, tooltip?: text, remove?: bool}",
    ),
    ("review.replyComment", "{text: text, author?: text}"),
    // Pivot tables.
    (
        "insert.pivotTable",
        "{source?: text = Sheet1!A1:E200, destination?: text = Sheet1!H3, name?: text, rows?: lines, columns?: lines, values?: lines, function?: sum|count|average|max|min|product|countNumbers|distinctCount|stdDev|stdDevP|var|varP, filters?: lines}",
    ),
    (
        "insert.recommendedPivotTables",
        "{source?: text = Sheet1!A1:E200, apply?: place, destination?: text = Sheet1!H3}",
    ),
    ("table.summarizePivot", "{destination?: text = Sheet1!H3}"),
    (
        "pivot.addField",
        "{pivot?: text, field: text, area: rows|columns|values|filters, func?: sum|count|average|max|min|product|countNumbers|distinctCount|stdDev|stdDevP|var|varP, name?: text, position?: place}",
    ),
    (
        "pivot.removeField",
        "{pivot?: text, field: text, area?: rows|columns|values|filters}",
    ),
    (
        "pivot.moveField",
        "{pivot?: text, field: text, from: rows|columns|values|filters, to: rows|columns|values|filters, position?: place}",
    ),
    (
        "pivot.valueSettings",
        "{pivot?: text, field: text, func?: sum|count|average|max|min|product|countNumbers|distinctCount|stdDev|stdDevP|var|varP, name?: text, showAs?: normal|percentOfGrandTotal|percentOfColumnTotal|percentOfRowTotal|runningTotal|rank, numberFormat?: text = #,##0}",
    ),
    (
        "pivot.filter",
        "{pivot?: text, field: text, selected?: lines}",
    ),
    (
        "pivot.sort",
        "{pivot?: text, field: text, order: asc|desc|none, by?: text}",
    ),
    (
        "pivot.group",
        "{pivot?: text, field: text, by: years|quarters|months|days|none}",
    ),
    (
        "pivot.collapse",
        "{pivot?: text, field: text, items?: lines, collapse?: bool}",
    ),
    (
        "pivot.layout",
        "{pivot?: text, layout?: compact|outline|tabular, grandTotalsRows?: bool, grandTotalsCols?: bool, subtotals?: top|bottom|none, style?: text, showHeaders?: bool}",
    ),
    (
        "pivot.calculatedField",
        "{pivot?: text, name: text, formula?: text = =Sales*0.1, delete?: bool, values?: bool}",
    ),
    (
        "insert.slicer",
        "{table?: text, column?: text, columns?: number, at?: text = H2, width?: number, height?: number}",
    ),
    (
        "table.insertSlicer",
        "{table?: text, column?: text, columns?: number, at?: text = H2, width?: number, height?: number}",
    ),
    (
        "slicer.toggle",
        "{slicer?: text, value: text, multi?: bool}",
    ),
    // Data.
    ("data.sortAscending", "{column?: text = B}"),
    ("data.sortDescending", "{column?: text = B}"),
    (
        "data.sort",
        "{keys: lines = B desc, header?: bool, by?: values|cellColor|fontColor, customList?: lines, orientation?: rows|columns, matchCase?: bool}",
    ),
    (
        "data.filterBy",
        "{column: text = B, values?: lines, blanks?: bool, custom.op?: =|<>|>|>=|<|<=, custom.value?: text, custom.op2?: =|<>|>|>=|<|<=, custom.value2?: text, custom.and?: bool, top.count?: number, top.bottom?: bool, top.percent?: bool, aboveAverage?: bool, clear?: bool}",
    ),
    (
        "data.removeDuplicates",
        "{columns?: lines = A, header?: bool}",
    ),
    (
        "data.textToColumns",
        "{delimiters?: lines, tab?: bool, space?: bool, fixedWidths?: lines, treatConsecutive?: bool, textQualifier?: text, destination?: text = B1}",
    ),
    (
        "data.validation",
        "{type: any|whole|decimal|list|date|time|textLength|custom, operator?: between|notBetween|equal|notEqual|greater|less|greaterOrEqual|lessOrEqual, formula1?: text, formula2?: text, ignoreBlank?: bool, dropdown?: bool, inputTitle?: text, inputMessage?: text, errorStyle?: stop|warning|information, errorTitle?: text, errorMessage?: text, clear?: bool}",
    ),
    (
        "data.group",
        "{rows?: text = 2:5, cols?: text = B:C, by?: rows|cols}",
    ),
    (
        "data.ungroup",
        "{rows?: text = 2:5, cols?: text = B:C, by?: rows|cols}",
    ),
    (
        "data.hideDetail",
        "{rows?: text = 2:5, cols?: text = B:C, by?: rows|cols, level?: number = 1 to 7}",
    ),
    (
        "data.showDetail",
        "{rows?: text = 2:5, cols?: text = B:C, by?: rows|cols, level?: number = 1 to 7}",
    ),
    (
        "data.showLevels",
        "{rows?: number = 1 to 8, cols?: number = 1 to 8}",
    ),
    (
        "data.subtotal",
        "{groupBy: text = A, function?: sum|count|average|max|min|product, columns: lines = C, header?: bool}",
    ),
    (
        "data.fromTextCsv",
        "{path: file, delimiter?: text, sheet?: text, at?: text = B2}",
    ),
    ("data.getData", "{path: file}"),
    (
        "data.goalSeek",
        "{set: text = B5, to: number, changing: text = B2}",
    ),
    ("data.scenarioManager", "{sheet?: text}"),
    (
        "data.scenarioAdd",
        "{name: text, changing: text = B2:B4, values?: lines, comment?: text}",
    ),
    ("data.scenarioSummary", "{resultCells?: text = B10}"),
    (
        "data.dataTable",
        "{range: text = D2:E10, rowInput?: text = B1, columnInput?: text = B2}",
    ),
    (
        "data.advancedFilter",
        "{criteria?: text = H1:I3, copyTo?: text = K1, unique?: bool}",
    ),
    (
        "data.consolidate",
        "{sources: lines = Sheet2!A1:C10, destination?: text = A1, function?: sum|count|countNums|average|max|min|product, topRow?: bool, leftColumn?: bool}",
    ),
    (
        "data.forecastSheet",
        "{timeline?: text = A2:A25, values?: text = B2:B25, periods?: number, end?: text, forecastStart?: text, confidenceInterval?: bool, confidence?: number = 1 to 99, seasonality?: number, fillMissing?: interpolate|zeros, aggregate?: average|count|counta|max|median|min|sum, statistics?: bool, chart?: line|column}",
    ),
    (
        "data.analysisToolPak",
        "{tool: anovaSingle|anovaTwoFactorWith|anovaTwoFactorWithout|correlation|covariance|descriptive|exponentialSmoothing|fTest|fourierAnalysis|histogram|movingAverage|randomNumberGeneration|rankPercentile|regression|sampling|tTestPaired|tTestEqual|tTestUnequal|zTest, range?: text = A1:C20, output?: text = E1, newSheet?: text, labels?: bool, groupedBy?: columns|rows, range1?: text = A1:A20, range2?: text = B1:B20, inputY?: text = B1:B20, inputX?: text = A1:A20, bins?: text = D1:D6, confidence?: number = 1 to 99, alpha?: number = 0 to 1, hypothesizedDifference?: number, variance1?: number, variance2?: number, rowsPerSample?: number, interval?: number, damping?: number = 0 to 1, summary?: bool, kthLargest?: number, kthSmallest?: number, pareto?: bool, cumulative?: bool, constantZero?: bool, residuals?: bool, standardizedResiduals?: bool, normalProbability?: bool, standardErrors?: bool, inverse?: bool, distribution?: uniform|normal|bernoulli|binomial|poisson|patterned|discrete, variables?: number, count?: number, from?: number, to?: number, mean?: number, standardDeviation?: number, p?: number, trials?: number, lambda?: number, step?: number, repeatEach?: number, repeatSequence?: number, valueRange?: text = A1:B6, method?: periodic|random, period?: number, samples?: number, seed?: number}",
    ),
    (
        "data.solver",
        "{objective: text = B10, goal?: max|min|value, value?: number, variables: text = B2:B4, constraints?: lines = B5 <= 10, nonNegative?: bool, method?: grg|simplex|evolutionary, keep?: bool, reports?: lines = answer, populationSize?: number, mutationRate?: number, randomSeed?: number, convergence?: number, generationsWithoutImprovement?: number, requireBounds?: bool, maxEvaluations?: number, integerOptimality?: number}",
    ),
    (
        "data.solverReport",
        "{reports: lines = answer, skipNotOptimal?: bool}",
    ),
    ("data.solverSaveModel", "{to: text = H1}"),
    ("data.solverLoadModel", "{from: text = H1:H6}"),
    (
        "analysis.addTotal",
        "{function?: sum|average|count|min|max|percentTotal|runningTotal, direction?: columns|rows}",
    ),
    (
        "analysis.addSparklines",
        "{type?: line|column|winLoss, direction?: rows|columns, markers?: bool}",
    ),
    // Formulas.
    (
        "formulas.defineName",
        "{name: text, refersTo?: text = =Sheet1!$A$1:$A$10, scope?: text, comment?: text, oldName?: text}",
    ),
    ("formulas.deleteName", "{name: text, scope?: text}"),
    (
        "formulas.createFromSelection",
        "{top?: bool, left?: bool, bottom?: bool, right?: bool}",
    ),
    (
        "formulas.functions",
        "{category?: Math|Statistical|Text|Logical|Lookup|DateTime|Financial|Information|Engineering|Database, search?: text}",
    ),
    ("formulas.showFormulas", "{on?: bool}"),
    (
        "formulas.watchWindow",
        "{add?: text = Sheet1!B5, remove?: text = Sheet1!B5}",
    ),
    // Review.
    (
        "review.protectSheet",
        "{password?: text, formatCells?: bool, formatColumns?: bool, formatRows?: bool, insertHyperlinks?: bool, insertRows?: bool, insertColumns?: bool, deleteRows?: bool, deleteColumns?: bool, sort?: bool, autofilter?: bool, selectLockedCells?: bool, selectUnlockedCells?: bool, editObjects?: bool, editScenarios?: bool}",
    ),
    (
        "review.allowEditRanges",
        "{action?: list|add|modify|delete|unlock, title?: text, range?: text = B2:D9, password?: text, newTitle?: text}",
    ),
    // View and pages.
    ("view.gridlines", "{on?: bool}"),
    ("view.headings", "{on?: bool}"),
    ("view.showZeros", "{on?: bool}"),
    ("view.showOutlineSymbols", "{on?: bool}"),
    ("view.showObjects", "{on?: bool}"),
    ("view.rightToLeft", "{on?: bool}"),
    ("view.freezePanes", "{cell?: text = B2}"),
    (
        "view.customViews",
        "{save?: text, show?: text, delete?: text}",
    ),
    (
        "pageLayout.size",
        "{paper: Letter|Legal|A4|A3|A2|A1|A0|A5|A6|Tabloid|Ledger|Executive|Statement|B4|B5|B6|B4 (ISO)|B5 (ISO)|B6 (ISO)|Envelope DL}",
    ),
    (
        "pageLayout.margins",
        "{preset?: normal|wide|narrow, left?: number, right?: number, top?: number, bottom?: number, header?: number, footer?: number}",
    ),
    (
        "pageLayout.printArea",
        "{range?: text = A1:F50, clear?: bool}",
    ),
    (
        "pageLayout.printTitles",
        "{rows?: text = 1:1, cols?: text = A:A}",
    ),
    (
        "pageLayout.scaleToFit",
        "{scale?: number = 10 to 400, width?: number, height?: number}",
    ),
    ("pageLayout.printGridlines", "{on?: bool}"),
    ("pageLayout.printHeadings", "{on?: bool}"),
    (
        "pageLayout.breaks",
        "{insert?: bool, remove?: bool, reset?: bool, cell?: text = B20}",
    ),
    (
        "pageLayout.headerFooter",
        "{header?: text = &C&A, footer?: text = &CPage &P of &N, differentFirst?: bool, differentOddEven?: bool, scaleWithDoc?: bool, alignWithMargins?: bool, firstHeader?: text, firstFooter?: text, evenHeader?: text, evenFooter?: text}",
    ),
    (
        "pageLayout.pageSetup",
        "{orientation?: portrait|landscape, paper?: Letter|Legal|A4|A3|A2|A1|A0|A5|A6|Tabloid|Ledger|Executive|Statement|B4|B5|B6|B4 (ISO)|B5 (ISO)|B6 (ISO)|Envelope DL, scale?: number = 10 to 400, fitWidth?: number, fitHeight?: number, fitToPage?: bool, centerH?: bool, centerV?: bool, gridlines?: bool, headings?: bool, draft?: bool, printArea?: text = A1:F50, titleRows?: text = 1:2, titleCols?: text = A:A, pageOrder?: downThenOver|overThenDown, excluded?: bool}",
    ),
    (
        "pageLayout.theme",
        "{name: Craft|Slate|Meadow|Ember|Ocean|Orchid|Graphite}",
    ),
    (
        "pageLayout.themeColors",
        "{name: Craft|Slate|Meadow|Ember|Ocean|Orchid|Graphite}",
    ),
    (
        "pageLayout.themeEffects",
        "{name: Craft|Slate|Meadow|Ember|Ocean|Orchid|Graphite}",
    ),
    ("pageLayout.background", "{path?: file, clear?: bool}"),
    // Macros and scripts.
    ("macro.rename", "{name: text, to: text}"),
    (
        "macro.run",
        "{name: text, inputs?: text = B2:D9, output?: text = F2, onConflict?: fail|overwrite|shiftDown|shiftRight, approve?: bool}",
    ),
    (
        "macro.check",
        "{name: text, inputs?: text = B2:D9, output?: text = F2}",
    ),
    (
        "macro.record",
        "{stop?: bool, cancel?: bool, relative?: bool, name?: text, shortcut?: text = Ctrl+Shift+M, description?: text}",
    ),
    ("automate.recordActions", "{stop?: bool, name?: text}"),
    ("automate.runScript", "{name: text, trusted?: bool}"),
];

/// What the panel does not offer.
pub(crate) const LEFT_OUT: LeftOut = &[
    ("file.new", Why::OwnWay),
    ("file.open", Why::OwnWay),
    ("file.save*", Why::OwnWay),
    ("file.close", Why::OwnWay),
    ("file.export*", Why::OwnWay),
    ("file.print*", Why::OwnWay),
    ("file.options", Why::Program),
    ("window.*", Why::OwnWay),
    ("cell.set", Why::OwnWay),
    ("range.setValues", Why::OwnWay),
    ("range.move", Why::OwnWay),
    ("selection.set", Why::OwnWay),
    ("selection.move", Why::OwnWay),
    ("selection.next", Why::OwnWay),
    ("selection.stats", Why::OwnWay),
    ("edit.undo", Why::OwnWay),
    ("edit.redo", Why::OwnWay),
    ("edit.copy", Why::OwnWay),
    ("edit.cut", Why::OwnWay),
    ("edit.paste", Why::OwnWay),
    ("edit.clearClipboard", Why::OwnWay),
    ("edit.beginEdit", Why::OwnWay),
    ("sheet.activate", Why::OwnWay),
    ("sheet.next", Why::OwnWay),
    ("sheet.previous", Why::OwnWay),
    ("sheet.read", Why::Program),
    ("cell.get", Why::Program),
    ("link.open", Why::OwnWay),
    ("control.press", Why::OwnWay),
    ("control.list", Why::Program),
    ("data.validate", Why::OwnWay),
    ("data.validationList", Why::OwnWay),
    ("review.showComments", Why::OwnWay),
    ("slicer.selectAll", Why::OwnWay),
    ("view.newWindow", Why::OwnWay),
    ("view.arrangeAll", Why::OwnWay),
    ("view.hideWindow", Why::OwnWay),
    ("view.unhideWindow", Why::OwnWay),
    ("view.switchWindows", Why::OwnWay),
    ("view.zoom*", Why::OwnWay),
    ("view.defaultZoom", Why::OwnWay),
    ("view.formulaBar", Why::OwnWay),
    ("view.statusBar", Why::OwnWay),
    ("view.showSheetTabs", Why::OwnWay),
    ("view.showHorizontalScrollBar", Why::OwnWay),
    ("view.showVerticalScrollBar", Why::OwnWay),
    ("view.macros", Why::OwnWay),
    ("draw.lasso", Why::Pointer),
    ("draw.stroke", Why::Pointer),
    ("document.inspect", Why::Program),
    ("history.list", Why::Program),
    ("app.commands", Why::Program),
    ("home.addIns", Why::Program),
    ("automate.newScript", Why::Program),
    ("automate.stopAction", Why::Program),
    ("macro.get", Why::Program),
    ("macro.save", Why::Program),
    ("pivot.fields", Why::Program),
    ("macro.debug", Why::Later),
    ("review.showNote", Why::Later),
    ("review.showAllNotes", Why::Later),
    ("view.normal", Why::Later),
    ("view.pageLayout", Why::Later),
    ("view.pageBreakPreview", Why::Later),
    ("view.showPageBreaks", Why::Later),
    ("view.ruler", Why::Later),
    // The engine's own word list is the computer's, which Windows and
    // Android do not have: they come with the dictionaries.
    ("review.spelling", Why::Later),
    ("review.addToDictionary", Why::Later),
    ("review.changeSpelling", Why::Later),
    ("review.thesaurus", Why::Later),
    // The app has no Python to run the code with.
    ("python.*", Why::Later),
];

/// The names of the cell styles every workbook has.
pub(crate) fn cell_styles() -> Vec<String> {
    let mut all: Vec<String> = [
        "Normal",
        "Good",
        "Bad",
        "Neutral",
        "Calculation",
        "Check Cell",
        "Explanatory Text",
        "Input",
        "Linked Cell",
        "Note",
        "Output",
        "Warning Text",
        "Title",
        "Heading 1",
        "Heading 2",
        "Heading 3",
        "Heading 4",
        "Total",
    ]
    .map(String::from)
    .to_vec();
    for part in ["", "20% - ", "40% - ", "60% - "] {
        all.extend((1..=6).map(|n| format!("{part}Accent{n}")));
    }
    all
}

/// `RRGGBB` as the engine keeps colours inside a whole cell style.
fn kept(color: &Value) -> Value {
    let hex = color.as_str().unwrap_or_default().trim_start_matches('#');
    u32::from_str_radix(hex, 16).map_or(json!("Auto"), |n| json!({ "Rgb": n }))
}

fn take(map: &mut Map<String, Value>, key: &str) -> Option<Value> {
    map.remove(key).filter(|v| !v.is_null())
}

fn lines(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Puts the answers of a form into the shapes the engine reads.
pub(crate) fn assemble(id: &str, map: &mut Map<String, Value>) {
    // `style: {"font.bold": true}` as `style: {font: {bold: true}}`.
    for inside in map.values_mut().filter_map(Value::as_object_mut) {
        for (key, value) in std::mem::take(inside) {
            match key.split_once('.') {
                Some((outer, inner)) => {
                    inside.entry(outer).or_insert_with(|| json!({}))[inner] = value;
                }
                None => {
                    inside.insert(key, value);
                }
            }
        }
    }
    // Colours the engine reads with a `#`.
    for value in map.values_mut() {
        if let Value::Object(inside) = value {
            for (key, v) in inside {
                if ["fill", "ink", "color", "low", "middle", "high"].contains(&key.as_str())
                    && let Some(text) = v.as_str()
                {
                    *v = json!(super::super::book::colored(text));
                }
            }
        }
    }
    for key in ["color", "fill", "line", "outline", "shadow"] {
        if let Some(text) = map.get(key).and_then(Value::as_str) {
            let text = super::super::book::colored(text);
            map.insert(key.into(), json!(text));
        }
    }
    match id {
        "home.formatCells" => {
            let Some(style) = map.get_mut("style").and_then(Value::as_object_mut) else {
                return;
            };
            if let Some(color) = style.get_mut("font").and_then(|f| f.get_mut("color")) {
                *color = kept(color);
            }
            if let Some(fill) = style.get_mut("fill").and_then(Value::as_object_mut) {
                for key in ["fg", "bg"] {
                    if let Some(color) = fill.get_mut(key) {
                        *color = kept(color);
                    }
                }
                fill.entry("pattern").or_insert(json!("Solid"));
            }
        }
        "home.orientation" => {
            if let Some(way) = take(map, "way") {
                map.insert("angle".into(), way);
            }
            map.entry("angle").or_insert(json!(0));
        }
        "home.conditionalFormat" => {
            let Some(rule) = map.get_mut("rule").and_then(Value::as_object_mut) else {
                return;
            };
            // The colours of a scale: two or three of them.
            let scale: Vec<Value> = ["low", "middle", "high"]
                .iter()
                .filter_map(|k| take(rule, k))
                .collect();
            if scale.len() > 1 {
                rule.insert("colors".into(), json!(scale));
            }
            let (fill, ink, bold) = (take(rule, "fill"), take(rule, "ink"), take(rule, "bold"));
            if fill.is_some() || ink.is_some() || bold.is_some() {
                let mut style = Map::new();
                if let Some(fill) = fill {
                    style.insert("fill".into(), fill);
                }
                let mut font = Map::new();
                font.extend(ink.map(|c| ("color".to_string(), c)));
                font.extend(bold.map(|b| ("bold".to_string(), b)));
                if !font.is_empty() {
                    style.insert("font".into(), Value::Object(font));
                }
                rule.insert("style".into(), Value::Object(style));
            }
        }
        "chart.changeColors" => {
            if let Some(colors) = map.get_mut("colors") {
                let all = lines(colors);
                *colors = json!(
                    all.iter()
                        .map(|c| super::super::book::colored(c))
                        .collect::<Vec<_>>()
                );
            }
        }
        // `B desc`: a column and which way.
        "data.sort" => {
            let by = take(map, "by");
            let list = take(map, "customList");
            if let Some(keys) = map.get_mut("keys") {
                let made: Vec<Value> = lines(keys)
                    .into_iter()
                    .map(|line| {
                        let (column, order) = match line.rsplit_once(' ') {
                            Some((c, "desc")) => (c.trim().to_string(), "desc"),
                            Some((c, "asc")) => (c.trim().to_string(), "asc"),
                            _ => (line, "asc"),
                        };
                        let mut key = json!({ "column": column, "order": order });
                        if let Some(by) = &by {
                            key["by"] = by.clone();
                        }
                        if let Some(list) = &list {
                            key["customList"] = list.clone();
                        }
                        key
                    })
                    .collect();
                *keys = json!(made);
            }
        }
        "data.textToColumns" => {
            let mut by = map.get("delimiters").map(lines).unwrap_or_default();
            for (key, c) in [("tab", "\t"), ("space", " ")] {
                if take(map, key) == Some(json!(true)) {
                    by.push(c.into());
                }
            }
            if !by.is_empty() {
                map.insert("delimiters".into(), json!(by));
            }
            if let Some(widths) = map.get_mut("fixedWidths") {
                let all: Vec<u32> = lines(widths)
                    .iter()
                    .filter_map(|w| w.parse().ok())
                    .collect();
                *widths = json!(all);
            }
        }
        "data.scenarioAdd" => {
            if let Some(values) = map.get_mut("values") {
                let all: Vec<Value> = lines(values)
                    .into_iter()
                    .map(|v| v.parse::<f64>().map_or(json!(v), |n| json!(n)))
                    .collect();
                *values = json!(all);
            }
        }
        "insert.pivotTable" => {
            let how = take(map, "function");
            if let Some(values) = map.get_mut("values")
                && let Some(how) = how
            {
                let all: Vec<Value> = lines(values)
                    .into_iter()
                    .map(|f| json!({ "field": f, "func": how }))
                    .collect();
                *values = json!(all);
            }
        }
        // None chosen: all of them again.
        "pivot.filter" => {
            map.entry("selected").or_insert(Value::Null);
        }
        _ => {}
    }
}
