"""Prepare an offline demo and a portable results page from the verified local builds."""
import argparse
from base64 import b64encode
from hashlib import sha256
from pathlib import Path
from statistics import median
from zipfile import ZipFile, ZIP_DEFLATED

from summarize import samples, ACTIVE, IDLE

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
LAB = ROOT / '.runtime/gui-lab'
OUT = ROOT / 'dist/OMP-Board-PoC-win-x64'
FILES = {'gpui': LAB/'target/release/omp-board.exe', 'react': LAB/'board.html'}


def data_url(name):
    return 'data:image/png;base64,' + b64encode((LAB/name).read_bytes()).decode()


def render(active, idle):
    def bars(rows, path, label, unit, digits):
        def get(r):
            for key in path.split('.'):
                r = r.get(key) if r else None
            return r
        series = []
        for app in ('gpui', 'react'):
            vals = [get(r) for r in rows if r['app'] == app]
            if None in vals:
                return f'<article><h3>{label}</h3><p>计数器数据不完整。</p></article>'
            series.append((min(vals), median(vals), max(vals)))
        limit = max(s[2] for s in series) or 1
        out = f'<article><h3>{label} <small>{unit}</small></h3>'
        for (lo, mid, hi), name in zip(series, ['GPUI', 'Chrome']):
            out += f"""<div class="reading"><b>{name}</b>
              <div class="track"><i style="width:{mid/limit*100:.4f}%"></i></div>
              <strong>{mid:.{digits}f}</strong></div>
              <div class="extent">{lo:.{digits}f} – {hi:.{digits}f}</div>"""
        return out+'</article>'

    metrics = []
    for key, name, unit, digits in [
        ('private_mib','私有提交量','MiB',1),
        ('cpu_pct_one_core','进程组 CPU','单核 %',2),
        ('gpu.busiest_engine_pct','最忙 GPU 引擎','%',3),
    ]:
        metrics.append(bars(idle,'idle.'+key,name,unit,digits))
        metrics.append(bars(active,'active.'+key,name,unit,digits))
        metrics.append(bars(active,'minimized.'+key,name,unit,digits))
    groups = [
        ('静置','每端 2 轮 · 启动后等 60 秒，再采集 30 秒。',metrics[::3]),
        ('更新','每端 4 轮 · 每 500 ms 更新一次，约 4 秒。',metrics[1::3]),
        ('最小化','每端 4 轮 · 最小化约 3 秒，恢复后检查序号。',metrics[2::3]),
        ('窗口与标记','每端 4 轮 · 仅报告应用标题标记和窗口状态，不代表屏幕呈现或键鼠已可用。',
         [bars(active,key,name,'ms',1) for key,name in [
             ('ready_ms','启动到初始标记'),('restore_visible_ms','窗口恢复可见'),('restore_ready_ms','恢复到标题序号追平')]])
    ]
    sections = ''.join(f'<section><h2>{name}</h2><p>{note}</p><div class="grid">{"".join(items)}</div></section>'
                       for name,note,items in groups)
    return f"""<!doctype html><html lang="zh-CN"><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; style-src 'unsafe-inline'">
<title>OMP 工作台 · 独立窗口实测</title>
<style>
*{{box-sizing:border-box}}
body{{font:15px/1.65 'Microsoft YaHei UI',sans-serif;margin:0;color:#183442;background:#f3f7f9}}
header{{background:#102e39;color:white;padding:23px 0 30px}}
main,header>div{{width:min(1140px,93%);margin:auto}}
h1,h2,h3,p{{margin:0}}h1{{font-size:30px}}h2{{font-size:19px}}h3{{font-size:15px;margin-bottom:16px}}
header small{{color:#93e5ce;letter-spacing:.06em}}
p{{color:#4e6470}}header p{{color:#d3e6ee}}
section{{margin:22px 0}}section>p{{margin:3px 0 11px}}.grid{{display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:14px}}
article,aside,details{{background:white;padding:16px 19px;border-radius:8px;border:1px solid #d7e4e6}}
.reading{{display:grid;grid-template-columns:64px 1fr 65px;align-items:center;gap:4px;font-size:13px}}
strong,.extent{{text-align:right;font-variant-numeric:tabular-nums}}
.track{{background:#eff3f6;height:9px}} i{{display:block;height:100%;background:#11836e}}
.extent,h3 small{{color:#586d79;font-size:12px;font-weight:400}} h3 small{{float:right}}
.extent+.reading{{margin-top:8px}}.extent+.reading i{{background:#315abb}}
aside{{margin-top:18px;border-left:4px solid #11836e}}
details{{margin:10px 0}}summary{{cursor:pointer;font-weight:600}}
img{{display:block;width:100%;margin:12px 0 4px}}aside p+p{{margin-top:9px}}
@media(max-width:850px){{.grid{{grid-template-columns:1fr}} h1{{font-size:24px}}}}
@media print{{section{{break-inside:avoid}}body{{print-color-adjust:exact}}}}
</style>
<header><div><small>OMP 工作台　/　PoC 010</small><h1>同一屏看板，两种独立窗口</h1>
<p>Rust + GPUI 对照 React + 独立 Chrome，20 张卡片，共用 9 帧离线场景。</p></div></header>
<main><aside><b>怎样读这份结果</b>
<p>绿色为原生窗口，蓝色为独立 Chrome 整组进程。每图从零起算，横条和粗体为跨轮中位数，下面为最小值和最大值。各图刻度不同。</p>
<p>两端使用隔离的 Windows 桌面，Chrome 每轮新建配置。私有提交量与实际占用的物理内存不同。结果不代表已开浏览器再开一页的成本。</p></aside>
{sections}
<aside><b>实验限制</b><p>CPU 以一个逻辑核为 100%。GPU 只统计进程组内可匹配的引擎，不含系统桌面合成。短时零读数无法证明没有开销。启动含初始化，窗口标题更新时机也因框架而异。真实前台输入、整日常驻、工作机表现和 OMP 仍需验证。</p></aside>
<section><h2>查看界面</h2>
<details open><summary>原生 GPUI · 真实窗口首屏</summary><img alt="GPUI 界面" src="{data_url('native-initial.png')}"></details>
<details><summary>网页对照 · React 生产构建</summary><img alt="React 界面" src="{data_url('react.png')}"></details>
<details><summary>原生 GPUI · 问题转交后的旧预览</summary><img alt="转交后冻结原入口" src="{data_url('native-stale.png')}"></details>
</section></main></html>"""


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--demo-only', action='store_true', help='package the three-column demo without measurements')
    options = parser.parse_args()
    contents = {p.name:p.read_bytes() for p in FILES.values()}
    if options.demo_only:
        OUT = ROOT / 'dist/OMP-Board-3col-win-x64'
        for binary in FILES.values():
            if binary.stat().st_mtime < (HERE/'board.json').stat().st_mtime:
                raise RuntimeError(f'Rebuild {binary.name} with the current fixture')
    else:
        active, idle, hashes = samples(LAB)
        for name, file in FILES.items():
            if sha256(contents[file.name]).hexdigest() != hashes[name]:
                raise RuntimeError(f'Rebuild and measure the same {name} artifact before packaging')
        contents['实测结果.html'] = render(active, idle).encode('utf-8')
        for name in (ACTIVE, IDLE):
            contents[name]=(LAB/name).read_bytes()
    OUT.mkdir(parents=True, exist_ok=True)
    contents['试用说明.txt'] = (HERE/'试用说明.txt').read_text(encoding='utf-8').encode('utf-8-sig')
    contents['SHA256SUMS.txt']=''.join(f'{sha256(data).hexdigest()}  {name}\n' for name,data in contents.items()).encode()
    archive = OUT.with_suffix('.zip')
    with ZipFile(archive, 'w', compression=ZIP_DEFLATED) as z:
        for name, data in contents.items():
            (OUT/name).write_bytes(data)
            z.writestr(name, data)
    with ZipFile(archive) as z:
        assert z.testzip() is None
        for name, data in contents.items():
            assert z.read(name) == data
    print(archive, archive.stat().st_size, 'bytes')
