"""Asl obyektivkadan joy-belgili shablon (template.docx) yasaydi. Bir marta ishlatiladi."""
import copy, docx
from docx.oxml.ns import qn

SRC = "/home/claude/orig.docx"
d = docx.Document(SRC)
P = d.paragraphs

def set_text(p, text, bold_prefix=None, keep_run=None):
    """Paragrafdagi barcha run'larni o'chirib, bitta (yoki prefiks+matn) run qo'yadi.
    keep_run - formatlash olinadigan run indeksi."""
    runs = p.runs
    base = runs[keep_run if keep_run is not None else -1]
    rpr = copy.deepcopy(base._r.find(qn("w:rPr")))
    for r in list(p._p.findall(qn("w:r"))):
        p._p.remove(r)
    def add(txt, bold=None):
        r = p.add_run()
        if rpr is not None:
            r._r.insert(0, copy.deepcopy(rpr))
        # tab belgilarini to'g'ri qo'shish
        parts = txt.split("\t")
        for i, part in enumerate(parts):
            if i: r.add_tab()
            if part: r.add_text(part)
        if bold is not None:
            r.bold = bold
        return r
    if bold_prefix:
        add(bold_prefix, True)
    add(text, False if bold_prefix else None)

# Sarlavha F.I.Sh. (markazlashgan, qalin, 14pt)
set_text(P[1], "{{fio}}", keep_run=2)
P[1].alignment = 1
# Rasm "anchor" tufayli matnni biroz chapga surmaslik uchun o'ng chekinish
P[1].paragraph_format.right_indent = docx.shared.Cm(2.5)

set_text(P[3],  "{{birth_date}}\t{{birth_place}}", keep_run=0)
set_text(P[5],  "{{nationality}}\t{{party}}", keep_run=0)
set_text(P[7],  "{{education}}\t{{university}}", keep_run=0)
set_text(P[9],  "{{speciality}}", keep_run=0)
set_text(P[10], "{{license}}", bold_prefix=" Prava: ", keep_run=2)
set_text(P[12], "{{degree}}\t{{title}}", keep_run=0)
# chet tillari / harbiy unvon: tab bilan tekislaymiz
set_text(P[13], "Harbiy (maxsus) unvoni:", bold_prefix="Qaysi chet tillarini biladi:\t", keep_run=0)
for r in P[13].runs: r.bold = True
set_text(P[14], "{{languages}}\t{{military}}", keep_run=1)
set_text(P[16], "{{awards}}", keep_run=0)
set_text(P[19], "{{deputy}}", keep_run=0)
set_text(P[20], "Tel: {{phone}}", keep_run=0)
set_text(P[24], "{{work}}", keep_run=0)
set_text(P[36], "{{fio}}  yaqin qarindoshlari xaqida", keep_run=0)

# P[7]: tab 4320 ga tekislansin
P[7].paragraph_format.tab_stops.add_tab_stop(docx.shared.Twips(4320))
P[3].paragraph_format.tab_stops.add_tab_stop(docx.shared.Twips(4320))
P[5].paragraph_format.tab_stops.add_tab_stop(docx.shared.Twips(4320))
P[12].paragraph_format.tab_stops.add_tab_stop(docx.shared.Twips(4320))

# Bo'sh paragraflar (25-35) o'chiriladi: ish tarixi uzunligiga qarab o'zi cho'ziladi
for p in P[25:36]:
    p._p.getparent().remove(p._p)
# Qarindoshlar sarlavhasi yangi sahifadan boshlansin
P[36].paragraph_format.page_break_before = True

# Jadval: 1-qatordan (Otasi) boshqa qatorlarni o'chirib, 1-qatorni andoza qilamiz
t = d.tables[0]
tpl = t.rows[1]._tr
for tr in list(t._tbl.findall(qn("w:tr")))[2:]:
    t._tbl.remove(tr)
# tpl ichidagi barcha katakni bitta paragrafga keltirib joy-belgi qo'yamiz
keys = ["rel", "name", "birth", "job", "address"]
for tc, key in zip(tpl.findall(qn("w:tc")), keys):
    paras = tc.findall(qn("w:p"))
    for extra in paras[1:]:
        tc.remove(extra)
cells = t.rows[1].cells
for c, key in zip(cells, keys):
    p = c.paragraphs[0]
    set_text(p, "{{%s}}" % key, keep_run=0)

d.save("template.docx")
print("OK")
