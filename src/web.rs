//! Single-file standalone HTML5/JS export emitter (`inzemal build --web <file.inz>`).
//!
//! Produces one self-contained `.html` file with zero external dependencies,
//! dark theme, multi-notation formatter (`Standard`/`Scientific`/`Engineering`/`Logarithmic`),
//! `1x / 10x / 100x / Max` bulk buy controls, tabs, and `localStorage` offline catch-up.

use crate::ast::{
    AutobuyerMode, BinaryOp, ChallengeHandicap, Expr, ExprKind, Item, Program, UnaryOp,
};

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn json_str(s: &str) -> String {
    format!("{s:?}")
}

fn expr_to_json(e: &Expr<'_>) -> String {
    match &e.kind {
        ExprKind::Number(n) => format!("{{\"k\":\"num\",\"m\":{:?},\"e\":{}}}", n.mantissa, n.exponent),
        ExprKind::Bool(b) => format!("{{\"k\":\"bool\",\"v\":{b}}}"),
        ExprKind::Ident(name) => format!("{{\"k\":\"id\",\"n\":{}}}", json_str(name)),
        ExprKind::BuyMax(g) => format!("{{\"k\":\"bmax\",\"g\":{}}}", json_str(g)),
        ExprKind::BuyN { generator, count } => format!(
            "{{\"k\":\"bn\",\"g\":{},\"c\":{}}}",
            json_str(generator),
            expr_to_json(count)
        ),
        ExprKind::Softcap { value, start, power } => format!(
            "{{\"k\":\"sc\",\"v\":{},\"s\":{},\"p\":{}}}",
            expr_to_json(value),
            expr_to_json(start),
            expr_to_json(power)
        ),
        ExprKind::Member { object, field } => format!(
            "{{\"k\":\"mem\",\"o\":{},\"f\":{}}}",
            expr_to_json(object),
            json_str(field)
        ),
        ExprKind::Call { callee, args } => format!(
            "{{\"k\":\"call\",\"fn\":{},\"args\":[{}]}}",
            expr_to_json(callee),
            args.iter().map(expr_to_json).collect::<Vec<_>>().join(",")
        ),
        ExprKind::Unary { op, operand } => {
            let op_s = match op {
                UnaryOp::Neg => "neg",
                UnaryOp::Not => "not",
            };
            format!("{{\"k\":\"un\",\"op\":\"{op_s}\",\"x\":{}}}", expr_to_json(operand))
        }
        ExprKind::Binary { op, lhs, rhs } => {
            let op_s = match op {
                BinaryOp::Add => "+",
                BinaryOp::Sub => "-",
                BinaryOp::Mul => "*",
                BinaryOp::Div => "/",
                BinaryOp::Pow => "^",
                BinaryOp::Gt => ">",
                BinaryOp::GtEq => ">=",
                BinaryOp::Lt => "<",
                BinaryOp::LtEq => "<=",
                BinaryOp::Eq => "==",
                BinaryOp::NotEq => "!=",
                BinaryOp::And => "&&",
                BinaryOp::Or => "||",
            };
            format!(
                "{{\"k\":\"bin\",\"op\":\"{op_s}\",\"l\":{},\"r\":{}}}",
                expr_to_json(lhs),
                expr_to_json(rhs)
            )
        }
    }
}

fn assign_to_json(a: &crate::ast::AssignStmt<'_>) -> String {
    let op = match a.op {
        crate::ast::AssignOp::Assign => "=",
        crate::ast::AssignOp::AddAssign => "+=",
        crate::ast::AssignOp::SubAssign => "-=",
        crate::ast::AssignOp::MulAssign => "*=",
        crate::ast::AssignOp::DivAssign => "/=",
    };
    let fields = a
        .target
        .fields
        .iter()
        .map(|f| json_str(f))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"root\":{},\"fields\":[{fields}],\"op\":\"{op}\",\"val\":{}}}",
        json_str(a.target.root),
        expr_to_json(&a.value)
    )
}

fn program_to_spec_json(program: &Program<'_>) -> String {
    let mut curs = Vec::new();
    let mut gens = Vec::new();
    let mut upgs = Vec::new();
    let mut scs = Vec::new();
    let mut mss = Vec::new();
    let mut achs = Vec::new();
    let mut autos = Vec::new();
    let mut chs = Vec::new();
    let mut pres = Vec::new();
    let mut save_key = "slot0.bin";

    let mut tabs: Vec<&str> = Vec::new();
    let mut fnv: u64 = 0xcbf29ce484222325;
    let mut mix = |bytes: &[u8]| {
        for &b in bytes {
            fnv ^= b as u64;
            fnv = fnv.wrapping_mul(0x100000001b3);
        }
        fnv ^= 0xff;
        fnv = fnv.wrapping_mul(0x100000001b3);
    };
    mix(b"INZ2");

    for item in &program.items {
        match item {
            Item::Currency(c) => {
                mix(b"C");
                mix(c.name.as_bytes());
                curs.push(format!("{{\"n\":{},\"init\":{}}}", json_str(c.name), expr_to_json(&c.init)));
            }
            Item::Generator(g) => {
                mix(b"G");
                mix(g.name.as_bytes());
                let cost = g.cost.as_ref().map(expr_to_json).unwrap_or_else(|| "null".into());
                let rate = g.rate.as_ref().map(expr_to_json).unwrap_or_else(|| "null".into());
                let cur = g.cost_currency.or(g.currency).map(json_str).unwrap_or_else(|| "null".into());
                let prod = g.produces.or(g.currency).map(json_str).unwrap_or_else(|| "null".into());
                let unlock = g.unlock.as_ref().map(expr_to_json).unwrap_or_else(|| "null".into());
                let tab = g.tab.unwrap_or("Main");
                if !tabs.contains(&tab) {
                    tabs.push(tab);
                }
                gens.push(format!(
                    "{{\"n\":{},\"cost\":{cost},\"rate\":{rate},\"cur\":{cur},\"prod\":{prod},\"unlock\":{unlock},\"tab\":{}}}",
                    json_str(g.name),
                    json_str(tab)
                ));
            }
            Item::Upgrade(u) => {
                mix(b"U");
                mix(u.name.as_bytes());
                let cost = u.cost.as_ref().map(|c| expr_to_json(&c.amount)).unwrap_or_else(|| "null".into());
                let cur = u.cost.as_ref().and_then(|c| c.currency).map(json_str).unwrap_or_else(|| "null".into());
                let cost_scale = u.cost_scale.as_ref().map(expr_to_json).unwrap_or_else(|| "null".into());
                let unlock = u.unlock.as_ref().map(expr_to_json).unwrap_or_else(|| "null".into());
                let eff = u.effect.as_ref().map(assign_to_json).unwrap_or_else(|| "null".into());
                let max_lv = u.max_level.unwrap_or(1);
                let tab = u.tab.unwrap_or("Main");
                if !tabs.contains(&tab) {
                    tabs.push(tab);
                }
                upgs.push(format!(
                    "{{\"n\":{},\"cost\":{cost},\"scale\":{cost_scale},\"unlock\":{unlock},\"cur\":{cur},\"max\":{max_lv},\"eff\":{eff},\"tab\":{}}}",
                    json_str(u.name),
                    json_str(tab)
                ));
            }
            Item::Softcap(s) => {
                let t = s.target.map(json_str).unwrap_or_else(|| "null".into());
                let st = s.starts_at.as_ref().map(expr_to_json).unwrap_or_else(|| "null".into());
                let p = s.power.as_ref().map(expr_to_json).unwrap_or_else(|| "null".into());
                scs.push(format!("{{\"n\":{},\"t\":{t},\"s\":{st},\"p\":{p}}}", json_str(s.name)));
            }
            Item::Milestone(m) => {
                mix(b"M");
                mix(m.name.as_bytes());
                let r = m.requires.as_ref().map(expr_to_json).unwrap_or_else(|| "null".into());
                let e = m.effect.as_ref().map(assign_to_json).unwrap_or_else(|| "null".into());
                mss.push(format!("{{\"n\":{},\"req\":{r},\"eff\":{e}}}", json_str(m.name)));
            }
            Item::Achievement(a) => {
                mix(b"A");
                mix(a.name.as_bytes());
                let r = a.requires.as_ref().map(expr_to_json).unwrap_or_else(|| "null".into());
                let e = a.effect.as_ref().map(assign_to_json).unwrap_or_else(|| "null".into());
                achs.push(format!("{{\"n\":{},\"req\":{r},\"eff\":{e}}}", json_str(a.name)));
            }
            Item::Autobuyer(a) => {
                mix(b"AB");
                mix(a.name.as_bytes());
                let t = a.target.map(json_str).unwrap_or_else(|| "null".into());
                let ub = a.unlocked_by.map(json_str).unwrap_or_else(|| "null".into());
                let mode = match a.mode {
                    AutobuyerMode::Single => "single",
                    AutobuyerMode::Max => "max",
                };
                autos.push(format!(
                    "{{\"n\":{},\"t\":{t},\"iv\":{:?},\"mode\":\"{mode}\",\"ub\":{ub}}}",
                    json_str(a.name),
                    a.interval.unwrap_or(0.1)
                ));
            }
            Item::Challenge(ch) => {
                mix(b"CH");
                mix(ch.name.as_bytes());
                let g = ch.goal.as_ref().map(expr_to_json).unwrap_or_else(|| "null".into());
                let (hk, hp) = match &ch.handicap {
                    Some(ChallengeHandicap::DisableUpgrades) => ("\"disable_upgrades\"", "null".into()),
                    Some(ChallengeHandicap::RatePow(e)) => ("\"rate_pow\"", expr_to_json(e)),
                    None => ("null", "null".into()),
                };
                let r = ch.reward.as_ref().map(assign_to_json).unwrap_or_else(|| "null".into());
                chs.push(format!("{{\"n\":{},\"g\":{g},\"hk\":{hk},\"hp\":{hp},\"r\":{r}}}", json_str(ch.name)));
            }
            Item::Prestige(p) => {
                mix(b"P");
                mix(p.name.as_bytes());
                let req = p.requires.as_ref().map(expr_to_json).unwrap_or_else(|| "null".into());
                let unlock = p.unlock.as_ref().map(expr_to_json).unwrap_or_else(|| "null".into());
                let gain = p.gain.as_ref().map(assign_to_json).unwrap_or_else(|| "null".into());
                let recalc = p.recalc.as_ref().map(assign_to_json).unwrap_or_else(|| "null".into());
                let reset = p.reset.iter().map(|r| json_str(r)).collect::<Vec<_>>().join(",");
                let tab = p.tab.unwrap_or("Main");
                if !tabs.contains(&tab) {
                    tabs.push(tab);
                }
                pres.push(format!(
                    "{{\"n\":{},\"req\":{req},\"unlock\":{unlock},\"gain\":{gain},\"reset\":[{reset}],\"recalc\":{recalc},\"tab\":{}}}",
                    json_str(p.name),
                    json_str(tab)
                ));
            }
            Item::Save(s) => save_key = s.path,
            _ => {}
        }
    }
    if tabs.is_empty() {
        tabs.push("Main");
    }
    let schema_hex = format!("{fnv:016x}");

    format!(
        "{{\"saveKey\":{},\"saveVersion\":2,\"schemaHash\":{},\"tabs\":[{}],\"curs\":[{}],\"gens\":[{}],\"upgs\":[{}],\"scs\":[{}],\"mss\":[{}],\"achs\":[{}],\"autos\":[{}],\"chs\":[{}],\"pres\":[{}]}}",
        json_str(save_key),
        json_str(&schema_hex),
        tabs.iter().map(|t| json_str(t)).collect::<Vec<_>>().join(","),
        curs.join(","),
        gens.join(","),
        upgs.join(","),
        scs.join(","),
        mss.join(","),
        achs.join(","),
        autos.join(","),
        chs.join(","),
        pres.join(",")
    )
}

/// Emits a self-contained single-file HTML5 playable incremental game.
pub fn generate_web_html(program: &Program<'_>, title: &str) -> String {
    let safe_title = escape_html(title);
    let spec_json = program_to_spec_json(program);
    let mut out = String::with_capacity(14336);
    out.push_str("<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>");
    out.push_str(&safe_title);
    out.push_str("</title><style>\
*{box-sizing:border-box}body{margin:0;background:#0d1117;color:#e6edf3;font:14px/1.4 ui-sans-serif,system-ui,sans-serif}\
header{background:#161b22;border-bottom:1px solid #30363d;padding:12px 18px;display:flex;flex-wrap:wrap;gap:12px;align-items:center;justify-content:space-between}\
h1{margin:0;font-size:16px;color:#f59e0b}main{max-width:980px;margin:0 auto;padding:16px}\
.row{display:flex;flex-wrap:wrap;gap:8px;align-items:center}.cards{display:grid;grid-template-columns:repeat(auto-fit,minmax(160px,1fr));gap:8px;margin-bottom:12px}\
.card,.panel{background:#161b22;border:1px solid #30363d;border-radius:8px;padding:10px 12px}.panel{margin-bottom:8px;display:flex;flex-wrap:wrap;justify-content:space-between;align-items:center;gap:8px}\
.mono{font-family:ui-monospace,SFMono-Regular,Consolas,monospace;font-variant-numeric:tabular-nums}.muted{color:#8b949e;font-size:12px}\
button,select{background:#21262d;color:#e6edf3;border:1px solid #30363d;border-radius:6px;padding:6px 10px;font-size:12px;cursor:pointer}\
button:hover:not(:disabled){background:#30363d}button:disabled{opacity:.45;cursor:not-allowed}button.active,button.primary{background:#d97706;border-color:#d97706;color:#0d1117;font-weight:600}\
.banner{background:#1e293b;border:1px solid #d97706;border-radius:8px;padding:10px 12px;margin-bottom:12px;display:flex;justify-content:space-between;align-items:center}\
.tabs{display:flex;flex-wrap:wrap;gap:6px;margin-bottom:12px}\
</style></head><body><header><h1>");
    out.push_str(&safe_title);
    out.push_str("</h1><div class=\"row\"><select id=\"notation\"><option value=\"standard\">Standard</option><option value=\"scientific\">Scientific</option><option value=\"engineering\">Engineering</option><option value=\"logarithmic\">Logarithmic</option></select>\
<span class=\"muted\">Buy:</span><button data-buy=\"1\" class=\"active\">1x</button><button data-buy=\"10\">10x</button><button data-buy=\"100\">100x</button><button data-buy=\"max\">Max</button>\
<button id=\"earnBtn\" class=\"primary\">Earn +10</button><button id=\"saveBtn\">Save</button><button id=\"loadBtn\">Load</button></div></header>\
<main><div id=\"banner\"></div><div id=\"currencies\" class=\"cards\"></div><div class=\"tabs\" id=\"tabs\"></div><div id=\"view\"></div><div id=\"status\" class=\"muted mono\" style=\"margin-top:8px\"></div></main>\
<script>\nconst SPEC = ");
    out.push_str(&spec_json);
    out.push_str(";\n");
    out.push_str(r#"const Z={m:0,e:0},NAMED=["K","M","B","T","Qa","Qi","Sx","Sp","Oc","No"];
function bn(m,e=0){if(!m||!isFinite(m))return{m:0,e:0};let a=Math.abs(m);if(a>=1&&a<10)return{m,e};let sh=Math.floor(Math.log10(a));m/=Math.pow(10,sh);e+=sh;while(Math.abs(m)>=10){m*=.1;e++}while(Math.abs(m)<1){m*=10;e--}return{m,e}}
function toF(x){return(!x.m||x.e<-308)?0:x.e>308?Infinity*Math.sign(x.m):x.m*Math.pow(10,x.e)}
function add(a,b){if(!a.m)return b;if(!b.m)return a;let[h,l]=a.e>=b.e?[a,b]:[b,a];let d=h.e-l.e;return d>16?h:bn(h.m+l.m*Math.pow(10,-d),h.e)}
function sub(a,b){return add(a,{m:-b.m,e:b.e})}
function mul(a,b){return(!a.m||!b.m)?Z:bn(a.m*b.m,a.e+b.e)}
function div(a,b){return(!a.m||!b.m)?Z:bn(a.m/b.m,a.e-b.e)}
function pow(a,b){let p=toF(b);if(p===0)return{m:1,e:0};if(a.m<=0)return Z;let lv=(Math.log10(a.m)+a.e)*p;let ne=Math.floor(lv);return bn(Math.pow(10,lv-ne),ne)}
function cmp(a,b){if(!a.m&&!b.m)return 0;if(a.m>=0&&b.m<0)return 1;if(a.m<0&&b.m>=0)return-1;let s=a.m>=0?1:-1;return a.e!==b.e?(a.e>b.e?s:-s):(a.m===b.m?0:a.m>b.m?1:-1)}
function fmt(x,mode){if(!x.m||!isFinite(x.m))return"0";let neg=x.m<0?"-":"",m=Math.abs(x.m),e=x.e;if(mode!=="logarithmic"&&e>=-2&&e<3){let v=m*Math.pow(10,e);return neg+(v>=100?Math.round(v):Math.abs(v-Math.round(v))<1e-6?Math.round(v):v.toFixed(2))}if(mode==="scientific")return neg+m.toFixed(2)+"e"+e;if(mode==="engineering"){let r=((e%3)+3)%3,em=m*Math.pow(10,r);return neg+(em>=100?em.toFixed(1):em.toFixed(2))+"e"+(e-r)}if(mode==="logarithmic")return neg+"e"+(Math.log10(m)+e).toFixed(2);if(e<3003){let r=((e%3)+3)%3,g=Math.floor(e/3),s=(m*Math.pow(10,r)).toFixed(2);if(g>=1&&g<=10)return neg+s+NAMED[g-1];if(g===11)return neg+s+"Dc";let i=g-12;if(i<676)return neg+s+String.fromCharCode(65+Math.floor(i/26))+String.fromCharCode(65+(i%26))}return neg+m.toFixed(2)+"e"+e}
const curM=Object.fromEntries(SPEC.curs.map((c,i)=>[c.n,i])),genM=Object.fromEntries(SPEC.gens.map((g,i)=>[g.n,i])),msM=Object.fromEntries(SPEC.mss.map((m,i)=>[m.n,i]));
let S={cur:SPEC.curs.map(()=>({m:0,e:0})),own:SPEC.gens.map(()=>0),frac:SPEC.gens.map(()=>0),rm:SPEC.gens.map(()=>({m:1,e:0})),upg:SPEC.upgs.map(()=>0),ms:0,ach:0,autoEn:0,autoT:SPEC.autos.map(()=>0),actCh:-1,chDone:0,ticks:0,pres:0,saved:Math.floor(Date.now()/1000)};
let notation="standard",buyMode="1",tab="Generators",uiTab=SPEC.tabs[0]||"Main",banner=null,last=performance.now();
function softcapVal(val,st,p){return(val.m>0&&st.m>0&&cmp(val,st)>0)?mul(st,pow(div(val,st),p)):val}
function ev(x,owned){if(!x)return Z;switch(x.k){case"num":return{m:x.m,e:x.e};case"bool":return{m:x.v?1:0,e:0};case"sc":return softcapVal(ev(x.v,owned),ev(x.s,owned),ev(x.p,owned));case"id":if(x.n==="owned")return bn(owned||0,0);if(x.n==="total_ticks")return bn(S.ticks,0);if(x.n==="total_prestiges")return bn(S.pres,0);return curM[x.n]!==undefined?S.cur[curM[x.n]]:Z;case"mem":if(x.o.k==="id"&&genM[x.o.n]!==undefined){let gi=genM[x.o.n];return x.f==="rate"?gRate(gi):x.f==="cost"?gCost(gi):bn(S.own[gi],0)}return Z;case"call":if(x.fn.k==="mem"&&x.fn.o.k==="id"&&x.fn.f==="output")return gOut(genM[x.fn.o.n]);if(x.fn.k==="id"){let a=x.args.map(v=>ev(v,owned));switch(x.fn.n){case"floor":return a[0].e>=16?a[0]:a[0].e<0?Z:bn(Math.floor(toF(a[0])),0);case"ceil":return a[0].e>=16?a[0]:a[0].e<0?(a[0].m>0?{m:1,e:0}:Z):bn(Math.ceil(toF(a[0])),0);case"sqrt":return pow(a[0],{m:5,e:-1});case"log10":return a[0].m<=0?Z:bn(Math.log10(a[0].m)+a[0].e,0);case"ln":return a[0].m<=0?Z:bn((Math.log10(a[0].m)+a[0].e)*Math.LN10,0);case"exp10":{let v=toF(a[0]),ne=Math.floor(v);return bn(Math.pow(10,v-ne),ne)}case"min":return cmp(a[0],a[1])<=0?a[0]:a[1];case"max":return cmp(a[0],a[1])>=0?a[0]:a[1];case"clamp":{let lo=cmp(a[0],a[1])>=0?a[0]:a[1];return cmp(lo,a[2])<=0?lo:a[2]}case"lerp":return add(a[0],mul(sub(a[1],a[0]),a[2]))}}return Z;case"un":{let v=ev(x.x,owned);return x.op==="neg"?{m:-v.m,e:v.e}:{m:v.m?0:1,e:0}}case"bin":{let l=ev(x.l,owned),r=ev(x.r,owned);switch(x.op){case"+":return add(l,r);case"-":return sub(l,r);case"*":return mul(l,r);case"/":return div(l,r);case"^":return pow(l,r);case">":return{m:cmp(l,r)>0?1:0,e:0};case">=":return{m:cmp(l,r)>=0?1:0,e:0};case"<":return{m:cmp(l,r)<0?1:0,e:0};case"<=":return{m:cmp(l,r)<=0?1:0,e:0};case"==":return{m:cmp(l,r)===0?1:0,e:0};case"!=":return{m:cmp(l,r)!==0?1:0,e:0};case"&&":return{m:l.m&&r.m?1:0,e:0};case"||":return{m:l.m||r.m?1:0,e:0}}}}return Z}
function apply(a,owned){if(!a)return;let v=ev(a.val,owned);const op=(c,v)=>a.op==="="?v:a.op==="+="?add(c,v):a.op==="-="?sub(c,v):a.op==="*="?mul(c,v):div(c,v);if(a.fields.length===1&&a.fields[0]==="rate"&&genM[a.root]!==undefined){let gi=genM[a.root];S.rm[gi]=op(S.rm[gi],v);return}if(curM[a.root]!==undefined){let ci=curM[a.root];S.cur[ci]=op(S.cur[ci],v)}}
function isUnl(expr,owned){return !expr||!!ev(expr,owned).m}
function gCost(i){return ev(SPEC.gens[i].cost,S.own[i])}
function uCost(i){let u=SPEC.upgs[i],base=ev(u.cost,S.upg[i]);return u.scale?mul(base,pow(ev(u.scale,S.upg[i]),bn(S.upg[i],0))):base}
function gRate(i){let r=mul(ev(SPEC.gens[i].rate,S.own[i]),S.rm[i]);if(S.actCh>=0&&SPEC.chs[S.actCh].hk==="rate_pow")r=pow(r,ev(SPEC.chs[S.actCh].hp));return r}
function gOut(i){return S.own[i]?mul(gRate(i),bn(S.own[i],0)):Z}
function recalc(){for(let p of SPEC.pres)if(p.recalc)apply(p.recalc)}
function buyN(i,cap){let g=SPEC.gens[i];if(!isUnl(g.unlock,S.own[i]))return 0;let ci=curM[g.cur]||0,n=0;while(n<cap){let c=gCost(i);if(cmp(S.cur[ci],c)<0)break;S.cur[ci]=sub(S.cur[ci],c);S.own[i]++;n++;if(n>=10000)break}return n}
function buyUpg(i){if(S.actCh>=0&&SPEC.chs[S.actCh].hk==="disable_upgrades")return;let u=SPEC.upgs[i];if(!isUnl(u.unlock,S.upg[i])||S.upg[i]>=u.max)return;let ci=u.cur?(curM[u.cur]||0):0,c=uCost(i);if(cmp(S.cur[ci],c)<0)return;S.cur[ci]=sub(S.cur[ci],c);apply(u.eff,S.upg[i]);S.upg[i]++}
function tick(dt){for(let i=0;i<SPEC.gens.length;i++){let o=gOut(i);if(!o.m)continue;let d=mul(o,bn(dt,0)),g=SPEC.gens[i];if(genM[g.prod]!==undefined){let ti=genM[g.prod],tot=S.frac[ti]+toF(d),w=Math.floor(tot);S.own[ti]+=w;S.frac[ti]=tot-w}else{let ci=curM[g.prod]||0;S.cur[ci]=add(S.cur[ci],d)}}for(let sc of SPEC.scs){let ci=curM[sc.t],st=ev(sc.s);if(ci!==undefined&&cmp(S.cur[ci],st)>0)S.cur[ci]=softcapVal(S.cur[ci],st,ev(sc.p))}for(let i=0;i<SPEC.mss.length;i++)if(!(S.ms&(1<<i))&&ev(SPEC.mss[i].req).m){S.ms|=1<<i;apply(SPEC.mss[i].eff)}for(let i=0;i<SPEC.achs.length;i++)if(!(S.ach&(1<<i))&&ev(SPEC.achs[i].req).m){S.ach|=1<<i;apply(SPEC.achs[i].eff)}for(let i=0;i<SPEC.autos.length;i++){let a=SPEC.autos[i];if(!(S.autoEn&(1<<i)))continue;if(a.ub&&!(S.ms&(1<<msM[a.ub])))continue;S.autoT[i]+=dt;if(S.autoT[i]>=a.iv){S.autoT[i]-=a.iv;buyN(genM[a.t],a.mode==="max"?10000:1)}}S.ticks++}
function prestige(i){let p=SPEC.pres[i];if(!isUnl(p.unlock)||!ev(p.req).m)return;apply(p.gain);for(let name of p.reset){if(curM[name]!==undefined)S.cur[curM[name]]=ev(SPEC.curs[curM[name]].init);if(genM[name]!==undefined){let gi=genM[name];S.own[gi]=0;S.frac[gi]=0;S.rm[gi]={m:1,e:0}}}S.pres++;recalc()}
function save(){S.saved=Math.floor(Date.now()/1000);localStorage.setItem("inz_"+SPEC.saveKey,JSON.stringify({version:SPEC.saveVersion,schemaHash:SPEC.schemaHash,state:S}));document.getElementById("status").textContent="Saved v"+SPEC.saveVersion+" ("+SPEC.schemaHash.slice(0,8)+") at "+new Date().toLocaleTimeString()}
function load(){let raw=localStorage.getItem("inz_"+SPEC.saveKey);if(!raw)return;try{let pkg=JSON.parse(raw);if(pkg.version!==SPEC.saveVersion||pkg.schemaHash!==SPEC.schemaHash){document.getElementById("status").textContent="Incompatible save schema (ignored)";return}Object.assign(S,pkg.state);recalc();let before=S.cur[0],el=Math.max(0,Math.floor(Date.now()/1000)-S.saved);if(el>=2){let steps=Math.min(Math.floor(el/0.016),200000);for(let i=0;i<steps;i++)tick(0.016);banner={el,steps,gain:sub(S.cur[0],before)}}document.getElementById("status").textContent="Loaded save v"+pkg.version}catch(e){}}
SPEC.curs.forEach((c,i)=>S.cur[i]=ev(c.init));recalc();load();
document.getElementById("notation").onchange=e=>notation=e.target.value;
document.querySelectorAll("[data-buy]").forEach(b=>b.onclick=()=>{buyMode=b.dataset.buy;document.querySelectorAll("[data-buy]").forEach(x=>x.classList.toggle("active",x===b))});
document.getElementById("earnBtn").onclick=()=>{S.cur[0]=add(S.cur[0],{m:1,e:1})};
document.getElementById("saveBtn").onclick=save;document.getElementById("loadBtn").onclick=load;
const TAB_NAMES=["Generators","Upgrades","Autobuyers","Challenges","Milestones & Achievements"];
function render(){document.getElementById("banner").innerHTML=banner?`<div class="banner"><div><b>Welcome Back! Offline Gains:</b> <span class="mono">${banner.el}s (${banner.steps} ticks) → +${fmt(banner.gain,notation)}</span></div><button onclick="banner=null">Dismiss</button></div>`:"";document.getElementById("currencies").innerHTML=SPEC.curs.map((c,i)=>`<div class="card"><div class="muted">${c.n}</div><div class="mono" style="font-size:18px;font-weight:700">${fmt(S.cur[i],notation)}</div></div>`).join("");document.getElementById("tabs").innerHTML=TAB_NAMES.map(t=>`<button class="${t===tab?"active":""}" onclick="tab='${t}'">${t}</button>`).join("");const v=document.getElementById("view");if(tab==="Generators"){let sub=SPEC.tabs.length>1?`<div class="tabs">${SPEC.tabs.map(t=>`<button class="${t===uiTab?"active":""}" onclick="uiTab='${t}'">${t}</button>`).join("")}</div>`:"";v.innerHTML=sub+SPEC.gens.map((g,i)=>{if(g.tab!==uiTab||!isUnl(g.unlock,S.own[i]))return"";return`<div class="panel"><div><b>${g.n}</b> <span class="muted mono">→ ${g.prod} · owned ${S.own[i]} · +${fmt(gOut(i),notation)}/s · cost ${fmt(gCost(i),notation)}</span></div><button onclick="buyN(${i},${buyMode==="max"?10000:Number(buyMode)})">Buy ${buyMode==="max"?"Max":buyMode+"x"}</button></div>`}).join("")+SPEC.pres.map((p,i)=>{if(p.tab!==uiTab||!isUnl(p.unlock))return"";return`<div class="panel"><div><b>Prestige: ${p.n}</b></div><button ${ev(p.req).m?"":"disabled"} onclick="prestige(${i})">Ascend</button></div>`}).join("")}else if(tab==="Upgrades"){v.innerHTML=SPEC.upgs.map((u,i)=>{if(!isUnl(u.unlock,S.upg[i]))return"";return`<div class="panel"><div><b>${u.n}</b> <span class="muted mono">Lv ${S.upg[i]}/${u.max} · cost ${fmt(uCost(i),notation)}</span></div><button ${S.upg[i]>=u.max?"disabled":""} onclick="buyUpg(${i})">${S.upg[i]>=u.max?"Maxed":"Buy"}</button></div>`}).join("")||'<div class="muted">No upgrades.</div>'}else if(tab==="Autobuyers"){v.innerHTML=SPEC.autos.map((a,i)=>{let ok=!a.ub||(S.ms&(1<<msM[a.ub])),on=!!(S.autoEn&(1<<i));return`<div class="panel"><div><b>${a.n}</b> <span class="muted mono">${a.t} · ${a.mode} · ${a.iv}s</span></div><button ${ok?"":"disabled"} onclick="S.autoEn^=${1<<i}">${!ok?"Locked":on?"Enabled":"Disabled"}</button></div>`}).join("")||'<div class="muted">No autobuyers.</div>'}else if(tab==="Challenges"){v.innerHTML=SPEC.chs.map((c,i)=>{let act=S.actCh===i,done=!!(S.chDone&(1<<i));return`<div class="panel"><div><b>${c.n}</b> <span class="muted mono">${c.hk||"none"} ${done?"[DONE]":act?"[ACTIVE]":""}</span></div><div class="row">${act?`<button ${ev(c.g).m?"":"disabled"} onclick="S.chDone|=${1<<i};apply(SPEC.chs[${i}].r);S.actCh=-1">Complete</button><button onclick="S.actCh=-1">Exit</button>`:`<button onclick="S.actCh=${i}">Enter</button>`}</div></div>`}).join("")||'<div class="muted">No challenges.</div>'}else{v.innerHTML=`<div class="panel mono muted">Total ticks: ${S.ticks} · Total prestiges: ${S.pres} · Schema: ${SPEC.schemaHash.slice(0,8)}</div>`+SPEC.mss.map((m,i)=>`<div class="panel"><span>${S.ms&(1<<i)?"[x]":"[ ]"} ${m.n}</span><span class="muted">Milestone</span></div>`).join("")+SPEC.achs.map((a,i)=>`<div class="panel"><span>${S.ach&(1<<i)?"[x]":"[ ]"} ${a.n}</span><span class="muted">Achievement</span></div>`).join("")}}
function loop(now){let dt=Math.min(.1,Math.max(0,(now-last)/1000));last=now;tick(dt);render();requestAnimationFrame(loop)}requestAnimationFrame(loop);
</script></body></html>"#);
    out
}
