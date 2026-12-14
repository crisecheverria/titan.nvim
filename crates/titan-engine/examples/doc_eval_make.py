# Makes the test documents for doc_eval.rs: python3 doc_eval_make.py SRC_DIR
import zipfile, sys, os
from xml.sax.saxutils import escape as e
W='xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"'
def run(t,bold=False):
    rpr='<w:rPr><w:b/></w:rPr>' if bold else ''
    return f'<w:r>{rpr}<w:t xml:space="preserve">{e(t)}</w:t></w:r>'
def para(*runs,style=None):
    ppr=f'<w:pPr><w:pStyle w:val="{style}"/></w:pPr>' if style else ''
    return f'<w:p>{ppr}{"".join(runs)}</w:p>'
def docx(path, body, comments=None):
    ct='<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>'+('<Override PartName="/word/comments.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml"/>' if comments else '')+'</Types>'
    rels='<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>'
    drels='<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'+('<Relationship Id="rId9" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments" Target="comments.xml"/>' if comments else '')+'</Relationships>'
    doc=f'<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {W}><w:body>{body}</w:body></w:document>'
    with zipfile.ZipFile(path,'w',zipfile.ZIP_DEFLATED) as z:
        z.writestr('[Content_Types].xml',ct); z.writestr('_rels/.rels',rels); z.writestr('word/_rels/document.xml.rels',drels); z.writestr('word/document.xml',doc)
        if comments: z.writestr('word/comments.xml',f'<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:comments {W}>{comments}</w:comments>')
out=sys.argv[1]
# A: letter with three typos
docx(f'{out}/letter.docx', ''.join([
 para(run('Dear Ms Berg,')),
 para(run('Thank you for your message. We did not recieve the signed contract last week, so the start date has moved.')),
 para(run('The new start date is 14 March. Please send teh signed copy before then.')),
 para(run('If anything is unclear, we can definately find a time to talk.')),
 para(run('Kind regards,')),
 para(run('Jonas Holm')),
]))
# B: report, about 2 pages, facts buried
facts={4:'The total budget for Project Lantern is 184,000 euros, approved by the steering group in May.',
       9:'Maja Lind leads the project; Erik Sand handles the data work.',
       13:'A first draft is due on 3 September for internal review only.',
       21:'The final report is due on 9 October, and it goes to the board the week after.'}
filler=['The team met every second week to compare notes from the pilot sites and agree on next steps.',
 'Most of the early work went into cleaning the visitor data, which came from three different systems.',
 'Interviews with staff at the pilot libraries showed that evening opening hours mattered more than expected.',
 'The pilot covered six libraries in two regions, chosen to include both small towns and a large city.',
 'Feedback forms were collected at each site, and the response rate stayed above forty percent throughout.',
 'Several staff members asked for clearer guidance on how the new self-service machines should be introduced.',
 'Weekend visitors were mostly families, while weekday evenings drew students and people coming from work.',
 'The cost of extra staff hours was the largest single item, followed by the new booking software.',
 'Two sites had problems with the booking software in the first month, which were fixed by a later update.',
 'Visitors liked being able to book study rooms online, and bookings grew steadily over the summer.',
 'The report recommends keeping evening hours at the four busiest sites and reviewing the other two in spring.',
 'Some regions may need extra funding if the evening hours are made permanent across all their libraries.',
 'Risks include staff turnover and the chance that visitor numbers fall once the pilot is no longer new.',
 'The steering group will decide on a wider rollout once it has read the final report and the cost estimate.',
 'Appendix A lists the opening hours at each site, and Appendix B has the full results of the visitor survey.',
 'Data protection was checked by the legal team, and no personal data leaves the libraries\' own systems.',
 'A short training course for staff was tried at two sites and will be offered at all sites if the rollout goes ahead.',
 'Local newspapers covered the pilot twice, both times positively, which helped bring in new visitors.',
 'The project also tested longer loan periods for students, but the effect on returns was small.',
 'Next year the team wants to try opening one site on Sunday mornings to see who comes.',
 'All figures in this report are rounded to the nearest hundred unless stated otherwise.']
ps=[para(run('Project Lantern: evening opening at public libraries'),style='Heading1')]
fi=iter(filler)
for i in range(1,24):
    ps.append(para(run(facts.get(i) or next(fi))))
docx(f'{out}/report.docx',''.join(ps))
# C: reviewed doc: bold date split across runs, a comment, a tracked insertion
body=''.join([
 para(run('Workshop plan'),style='Heading1'),
 para(run('The workshop takes place on '),run('12 ',True),run('May',True),run(' in Room B, from nine to four.')),
 '<w:p><w:commentRangeStart w:id="0"/>'+run('Lunch is served in the staff kitchen.')+'<w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r></w:p>',
 '<w:p>'+run('Everyone should bring a laptop')+'<w:ins w:id="1" w:author="Maja Lind" w:date="2026-12-01T10:00:00Z">'+run(' and a charger')+'</w:ins>'+run('.')+'</w:p>',
 para(run('Questions go to Jonas Holm before the workshop.')),
])
docx(f'{out}/reviewed.docx', body, comments='<w:comment w:id="0" w:author="Erik Sand" w:date="2026-12-01T09:00:00Z"><w:p><w:r><w:t>Can we order vegetarian options?</w:t></w:r></w:p></w:comment>')
print('ok')
# D: long report, about 4 pages, the fact near the end
ps=[para(run('Project Lantern: full findings'),style='Heading1')]
regions=['In the north region, ','In the south region, ','At the city sites, ','At the small-town sites, ']
n=0
for r in regions:
    for f in filler:
        n+=1
        ps.append(para(run(r+f[0].lower()+f[1:])))
ps.insert(len(ps)-6, para(run('The final report is due on 9 October, and it goes to the board the week after.')))
docx(f'{out}/long-report.docx',''.join(ps))
# E: huge report, about 10 pages, the fact on page 9
ps=[para(run('Project Lantern: all site notes'),style='Heading1')]
for k in range(10):
    for f in filler:
        ps.append(para(run(f'Site note {k+1}: '+f)))
ps.insert(len(ps)-15, para(run('The final report is due on 9 October, and it goes to the board the week after.')))
docx(f'{out}/huge-report.docx',''.join(ps))
