import json
css = """<style>@page{size:A4;margin:18mm} body{font-family:'IBM Plex Sans Arabic','Noto Naskh Arabic',sans-serif;font-size:12pt;color:#111}
table{border-collapse:collapse;width:100%;margin-top:10px} td,th{border:1px solid #444;padding:6px 8px;text-align:start} th{background:#eee}
h1{font-size:20pt} .ltr{direction:ltr;unicode-bidi:isolate}</style>"""
rows_en=[("Haemoglobin","13.8","g/dL","13.0 - 17.0"),("Potassium","5.3","mmol/L","3.5 - 5.1"),("Creatinine","0.6","mg/dL","0.7 - 1.3"),("Glucose (fasting)","104","mg/dL","70 - 99"),("Vitamin B12","5 mg","dose","daily"),("Platelets","250","10^9/L","150 - 400")]
rows_ar=[("الهيموغلوبين","13.8","غ/دل","13.0 - 17.0"),("البوتاسيوم","5.3","ملمول/ل","3.5 - 5.1"),("الكرياتينين","0.6","ملغ/دل","0.7 - 1.3"),("الغلوكوز (صائم)","104","ملغ/دل","70 - 99"),("فيتامين ب12","5 mg","جرعة","يومياً"),("الصفائح الدموية","250","10^9/ل","150 - 400")]
def table(rows, head):
    h="".join(f"<th>{x}</th>" for x in head)
    b="".join("<tr>"+"".join(f"<td>{c}</td>" for c in r)+"</tr>" for r in rows)
    return f"<table><thead><tr>{h}</tr></thead><tbody>{b}</tbody></table>"
en = f"<html lang='en'><head><meta charset='utf-8'>{css}</head><body><h1>Lab Results</h1><p>Patient: Test Patient · Date: 2026-12-01 · Ref: HC-0042</p>{table(rows_en,['Test','Result','Unit','Reference range'])}<p>Note: potassium 5.3 is above range; creatinine 0.6 is below range. Repeat in 2 weeks.</p></body></html>"
ar = f"<html lang='ar' dir='rtl'><head><meta charset='utf-8'>{css}</head><body><h1>نتائج التحاليل</h1><p>المريض: مريض تجريبي · التاريخ: 2026-12-01 · المرجع: HC-0042</p>{table(rows_ar,['الفحص','النتيجة','الوحدة','المعدل الطبيعي'])}<p>ملاحظة: البوتاسيوم 5.3 أعلى من المعدل، والكرياتينين 0.6 أقل من المعدل. يُعاد الفحص بعد أسبوعين.</p></body></html>"
mixed = f"<html lang='ar' dir='rtl'><head><meta charset='utf-8'>{css}</head><body><h1>تقرير مختلط Mixed report</h1><p>يستخدم التطبيق محرك <span class='ltr'>OCRia-nano-1</span> لقراءة الصفحات، ويعمل على المعالج <span class='ltr'>(CPU)</span> دون حاجة إلى <span class='ltr'>GPU</span>.</p><p class='ltr' dir='ltr'>This paragraph is English inside an Arabic document, with the number 3.14 and the date 2026-12-16.</p><p>السعر: 1,250.75 جنيه — الكمية: 12 — الرمز: <span class='ltr'>AB-17/x</span></p></body></html>"
para = "Hypercube renders long documents page by page. This paragraph repeats to fill the page with realistic text, numbers like 12.5 and 0.03, and punctuation; " * 6
long = f"<html lang='en'><head><meta charset='utf-8'>{css}</head><body>" + "".join(f"<h2>Chapter {i}</h2><p>{para}</p><p>{para}</p><div style='break-after:page'></div>" for i in range(1,201)) + "</body></html>"
for n,h in [("gen-lab-en",en),("gen-lab-ar",ar),("gen-mixed-en-ar",mixed),("gen-long-200",long)]: open(f"{n}.html","w").write(h)
json.dump({"en":rows_en,"ar":rows_ar},open("truth.json","w"),ensure_ascii=False,indent=1)
