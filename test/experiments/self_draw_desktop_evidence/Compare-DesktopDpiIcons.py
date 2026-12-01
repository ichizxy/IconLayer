"""Compare the same raw BGRA evidence from clean revisions, without the Shell."""
import argparse
import json
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

PRIMARY = ("multi_ico", "multi_pe_ordinal", "padded_pe", "GAME")
HIGH = ("multi_ico", "multi_link_ico", "multi_pe_ordinal", "multi_pe_resource_id")
GEOMETRY = ("cell", "icon", "label", "hit_icon", "hit_label")
MATTE = (32, 48, 64)


def read(folder, name="result.json"):
    return json.loads((folder / name).read_text(encoding="utf-8-sig"))


def image(root, dpi, role, size, suffix=""):
    return Image.frombytes(
        "RGBA", size, (root / f"{dpi}-{role}{suffix}.bgra").read_bytes(), "raw", "BGRA"
    )


def body_on_matte(icon):
    result = Image.new("RGB", icon.size)
    result.putdata([
        tuple(min(255, v + (bg * (255 - a) + 127) // 255) for v, bg in zip((r,g,b), MATTE))
        for r, g, b, a in icon.getdata()
    ])
    return result


def distance(a, b):
    assert a.size == b.size
    changed = union = overlap = channel_delta = 0
    for p, q in zip(a.getdata(), b.getdata()):
        changed += p != q
        union += max(p[3], q[3]) > 32
        if min(p[3], q[3]) > 32:
            overlap += 1
            channel_delta += sum(abs(x-y) for x,y in zip(p[:3],q[:3]))
    return {
        "changed_bgra_pixels": changed,
        "visible_shape_iou": round(overlap / max(1, union), 6),
        "rgb_mae_within_both_visible_bodies": round(channel_delta / max(1, 3*overlap), 4),
    }


def stripe_transitions(icon, body_bounds):
    """Count high/low neutral teeth; the deliberately colored frame marker does not count."""
    if not body_bounds:
        return None
    left, top, right, bottom = body_bounds
    row = top + (bottom-top) // 4
    previous = None
    transitions = 0
    for x in range(left, right):
        r,g,b,a = icon.getpixel((x,row))
        if a < 190 or max(r,g,b)-min(r,g,b)>18:
            continue
        value = (r+g+b) / 3
        key = 0 if value<95 else 1 if value>155 else None
        if key is not None:
            transitions += previous is not None and previous != key
            previous = key
    return transitions


def by_case(run):
    return {role["case"]:role for role in run["roles"]}


def labels_painted(run, root, tag):
    w,h=run["surface_pixels"]
    actual=Image.frombytes("RGBA", (w,h),
                           (root/f'{run["dpi"]}-{tag}-surface.bgra').read_bytes(),"raw","BGRA")
    alpha=actual.getchannel("A")
    return [
        sum(alpha.crop(tuple(row["label"])).histogram()[17:])
        for row in run["geometry"]
    ]


def compare_run(old,new,baseline,candidate,tag):
    dpi=old["dpi"]
    assert dpi==new["dpi"]
    assert old["physical_canvas"]==new["physical_canvas"]
    edge=old["physical_canvas"]
    size=(edge,edge)
    geometry_equal=all(
        all(left[key]==right[key] for key in GEOMETRY)
        for left,right in zip(old["geometry"],new["geometry"],strict=True)
    )
    painted={
        "baseline":labels_painted(old,baseline,tag),
        "candidate":labels_painted(new,candidate,tag),
    }
    roles=[]
    for case,p in by_case(old).items():
        q=by_case(new)[case]
        a,b=(image(root,dpi,case,size) for root in (baseline,candidate))
        row={
            "case":case, "baseline_markers":p["matching_original_frame_marker"],
            "candidate_markers":q["matching_original_frame_marker"],
            "baseline_body":p["body_bounds"],"candidate_body":q["body_bounds"],
            "baseline_body_pixels":p["visible_pixels_alpha_gt_127"],
            "candidate_body_pixels":q["visible_pixels_alpha_gt_127"],
            "baseline_stripe_transitions":stripe_transitions(a,p["body_bounds"]),
            "candidate_stripe_transitions":stripe_transitions(b,q["body_bounds"]),
            "badge_quadrants_before_after":{
                badge:[p[f"{badge}_diff_tl_tr_bl_br"],q[f"{badge}_diff_tl_tr_bl_br"]]
                for badge in ("arrow","shield")
            },
            "badge_changed_bounds_before_after":{
                badge:[p[f"{badge}_changed_bounds"],q[f"{badge}_changed_bounds"]]
                for badge in ("arrow","shield")
            },
            "same_size_comparison":distance(a,b),
        }
        if case=="GAME":
            original=image(candidate,dpi,case,size,"-resource-reference")
            row.update(original_group_wh=new["explicit_group_frame"],
                       baseline_equal_shell_canvases=old["pixel_equal_shell_list_canvases"],
                       candidate_equal_shell_canvases=new["pixel_equal_shell_list_canvases"],
                       baseline_to_original=distance(a,original),
                       candidate_to_original=distance(b,original))
        roles.append(row)
    return {
        "dpi":dpi,"physical_canvas":edge,"geometry_unchanged":geometry_equal,
        "label_ink_by_sample":painted,"both_surfaces_painted_all_labels":all(
            v>0 for counts in painted.values() for v in counts),
        "cases":roles,
    }


def contact_sheet(pair, comparison, baseline, candidate):
    width=1300
    tile=306
    canvas=Image.new("RGB",(width,125+len(comparison["synthetic"])*185),MATTE)
    draw=ImageDraw.Draw(canvas)
    try:
        title=ImageFont.truetype("segoeui.ttf",23)
        label=ImageFont.truetype("segoeui.ttf",15)
    except OSError:
        title=label=ImageFont.load_default()
    draw.text((16,14),"Desktop icons — physical pixels, no zoom",font=title,fill="#f4f7fc")
    draw.text((16,48),"Within each tile: baseline left, candidate right. GAME uses the live 49-DIP icon setting; fixtures use 48 DIP.",
              font=label,fill="#d0dce8")
    titles=("Multi-frame ICO","Same-artwork PE group","Padded pseudo-256 in PE","GAME — explicit native source")
    for i,title_text in enumerate(titles):
        draw.text((66+i*tile,84),title_text,font=label,fill="#f4f7fc")
    for row_idx,sample in enumerate(comparison["synthetic"]):
        y=110+row_idx*185
        dpi=sample["dpi"]
        draw.text((10,y+11),f"{100*dpi//96}%",font=label,fill="#a8cae8")
        for col,case in enumerate(PRIMARY):
            if case=="GAME":
                if not comparison["game"]:
                    continue
                cfg=comparison["game"][row_idx]
            else:
                cfg=sample
            edge=cfg["physical_canvas"]
            r=next(x for x in cfg["cases"] if x["case"]==case)
            draw.text((65+col*tile,y+10),f"{edge} px",font=label,fill="#d0dce8")
            draw.line((62+col*tile,y+30,62+col*tile,y+170),fill="#466175")
            for idx,root in enumerate((baseline,candidate)):
                bitmap=body_on_matte(image(root,dpi,case,(edge,edge)))
                canvas.paste(bitmap,(67+col*tile+idx*146,y+30))
    canvas.save(pair/"same-physical-size.png")

def frame_detail(pair,comparison,baseline,candidate):
    """Small image of actual D2D pixels, including published-label geometry."""
    run=next(x for x in comparison["synthetic"] if x["dpi"]==144)
    dpi=run["dpi"]
    roles=("multi_ico","multi_pe_ordinal","padded_pe","runas_pe")
    result=Image.new("RGB",(740,322),MATTE)
    draw=ImageDraw.Draw(result)
    for y,key,root in ((35,"baseline",baseline),(180,"candidate",candidate)):
        raw=read(root)
        d=next(x for x in raw["runs"] if x["dpi"]==dpi)
        paint=Image.frombytes("RGBA",tuple(d["surface_pixels"]),
                              (root/f"{dpi}-synthetic-surface.bgra").read_bytes(),"raw","BGRA")
        draw.text((16,y+10),key.upper(),fill="#f4f7fc")
        for c,case in enumerate(roles):
            entry=next(item for item in d["geometry"] if item["name"]==case+" 图标")
            ix,iy,ir,ib=entry["icon"]
            lx,ly,lr,lb=entry["label"]
            sample=paint.crop((min(ix,lx)-3,iy-3,max(ir,lr)+3,max(lb,ib)+3))
            result.paste(body_on_matte(sample),(117+c*148,y))
    draw.text((16,8),"150%: Actual D2D backing, 72 physical pixels per icon canvas; no rescaling",fill="#d0dce8")
    result.save(pair/"d2d-icon-and-label-150.png")


def main(pair, retained_baseline=None):
    baseline=retained_baseline or pair/"baseline"
    candidate=pair/"candidate"
    old,new=read(baseline),read(candidate)
    comparison={
        "baseline_revision":(baseline/"revision.txt").read_text().strip(),
        "candidate_revision":(candidate/"revision.txt").read_text().strip(),
        "scope":"Injected DPI on both revisions; own D2D memory backing, no monitor setting changes.",
        "synthetic":[compare_run(a,b,baseline,candidate,"synthetic") for a,b in zip(
            old["runs"],new["runs"],strict=True)],
        "game":[compare_run(a,b,baseline,candidate,"game") for a,b in zip(
            old.get("game") or [],new.get("game") or [],strict=True)],
    }
    failures=[]
    for sample in comparison["synthetic"]+comparison["game"]:
        if not sample["geometry_unchanged"] or not sample["both_surfaces_painted_all_labels"]:
            failures.append({"dpi":sample["dpi"],"problem":"geometry drift or missing painted label"})
    for sample in comparison["synthetic"]:
        dpi=sample["dpi"]
        edge=sample["physical_canvas"]
        for r in sample["cases"]:
            case=r["case"]
            expect = ([[256,256]] if case in HIGH or case in {"intentional_sparse_ico","runas_pe"}
                      else {"padded_pe":[[128,128]],"bounded_16_link":[[16,16]],
                            "non_square_ico":[[256,128]]}.get(case))
            if expect is not None and r["candidate_markers"]!=expect:
                failures.append({"dpi":dpi,"case":case,"problem":"wrong independently marked frame",
                                 "expected":expect, "observed":r["candidate_markers"]})
            if case in {"intentional_sparse_ico","non_square_ico","bounded_16_link"}:
                x,y,x2,y2=r["candidate_body"]
                if abs(x+x2-edge)>2 or abs(y+y2-edge)>2:
                    failures.append({"dpi":dpi,"case":case,"problem":"visible body no longer centered"})
                if case=="intentional_sparse_ico" and abs((x2-x)*4-edge)>8:
                    failures.append({"dpi":dpi,"case":case,"problem":"intentional transparent margin lost"})
                if case=="non_square_ico" and abs(2*(y2-y)-(x2-x))>3:
                    failures.append({"dpi":dpi,"case":case,"problem":"visible aspect ratio lost"})
            if case=="runas_pe":
                for badge,corner in (("arrow",2),("shield",3)):
                    for difference in r["badge_quadrants_before_after"][badge]:
                        if difference[corner]==0 or any(x for i,x in enumerate(difference) if i!=corner):
                            failures.append({"dpi":dpi,"case":case,"problem":f"{badge} is absent or left its corner"})
                    old_box,new_box=r["badge_changed_bounds_before_after"][badge]
                    if old_box!=new_box:
                        failures.append({"dpi":dpi,"case":case,"problem":f"{badge} geometry changed",
                                         "before":old_box,"after":new_box})
    for sample in comparison["game"]:
        r=sample["cases"][0]
        if r["original_group_wh"]!=[128,128]:
            failures.append({"dpi":sample["dpi"],"problem":"approved GAME resource has changed"})
        ref=r["candidate_to_original"]
        if sample["physical_canvas"]<=128 and ref["changed_bgra_pixels"]!=0:
            failures.append({"dpi":sample["dpi"],"problem":"GAME does not match the independently read original"})
        if sample["physical_canvas"]>128 and (
            ref["visible_shape_iou"]<0.98 or
            ref["rgb_mae_within_both_visible_bodies"]>=r["baseline_to_original"]["rgb_mae_within_both_visible_bodies"]
        ):
            failures.append({"dpi":sample["dpi"],"problem":"GAME enlarged output drifts from the approved original"})
    comparison["failures"]=failures
    (pair/"comparison.json").write_text(json.dumps(comparison,ensure_ascii=False,indent=2),encoding="utf-8")
    contact_sheet(pair,comparison,baseline,candidate)
    frame_detail(pair,comparison,baseline,candidate)
    if failures:
        raise SystemExit(json.dumps(failures,ensure_ascii=False))


if __name__=="__main__":
    parser=argparse.ArgumentParser()
    parser.add_argument("paired_output",type=Path)
    parser.add_argument("--baseline",type=Path,help="reuse the same read-only baseline's raw folder")
    args=parser.parse_args()
    main(args.paired_output,args.baseline)
