import { createLock } from './lock.mjs';
import {importFiles, cachedFiles, saveProfile, listLibrary, clearProfile} from './library.mjs';
import {clearDownloads, download, httpsURL, packageSpec} from './download.mjs';

const words = {
  choose:['选择游戏','Choose a game'],ra2:['红色警戒 2','Red Alert 2'], yuri:['尤里的复仇','Yuri’s Revenge'],
  mode:['启动方式','Launch mode'],menu:['主菜单','Main menu'],battle:['快速开局','Quick battle'],
  loading:['正在检查资源…','Checking files…'],ready:['已缓存','Cached'],empty:['尚未导入','Not installed'],
  play:['开始游戏','Play'],get:['下载并开始游戏','Download & play'],
  about:['RERA21 是游戏引擎，请使用你拥有的游戏资源。','RERA21 is a game engine. Use game files you own.'],
  import:['导入本地资源','Import files'],manage:['资源管理','Manage files'],sources:['下载地址','Download links'],
  home:['官网 ↗','Website ↗'],license:['字体许可 ↗','Font license ↗'],
  hint:['首次下载后保存在本浏览器，下次可以直接开始。','Files are saved in this browser for future sessions.'],
  both:['包含红警 2 基础资源和两版战役。','Includes the base game and both campaigns.'],
  restart:['已在本浏览器中找到游戏资源。','Game files found in this browser.'],
  own:['选择本机的 ZIP 或 MIX 文件开始游戏。','Select a local ZIP or MIX files to play.'],
  download:['正在下载','Downloading'],verify:['正在校验','Verifying'],unpack:['正在导入','Importing'],
  launch:['正在启动游戏…','Starting game…'],font:['正在准备界面字体…','Preparing fonts…'],
  saving:['正在保存资源，请勿关闭…','Saving files. Keep this tab open…'],cancel:['取消','Cancel'],
  interrupted:['已取消。再次下载时会尝试续传。','Cancelled. The next download will try to resume.'],
  importHelp:['选择游戏目录、ZIP，或一次选中全部 MIX。尤里需要红警 2 基础文件。影片和字幕可选。文件只在本机读取。',
    'Choose a game folder, a ZIP, or all MIX files together. Yuri requires the base game. Movies and subtitles are optional. Your files stay on this device.'],
  pick:['选择 ZIP / MIX','Choose ZIP / MIX'],folder:['选择文件夹','Choose folder'],
  save:['在本浏览器中保存资源','Remember files in this browser'],
  urlLabel:['资源包地址（HTTPS ZIP）','Resource URL (HTTPS ZIP)'],restore:['恢复默认','Restore default'],
  paste:['粘贴','Paste'],clipboard:['请手动粘贴地址。','Paste the link manually.'],
  urlHelp:['默认包会校验大小和 SHA-256。自填链接须允许浏览器跨站读取，仅使用可信来源。',
    'Default packs are checked for size and SHA-256. Custom links must allow cross-origin downloads. Use only trusted sources.'],
  directLink:['单独下载 ZIP ↗','Download ZIP separately ↗'],fetch:['下载并启动','Download & play'],
  fontHelp:['自选字体（TTF / OTF）','Custom font (TTF / OTF)'],fontError:['无法加载字体。请检查网络或在导入面板中选择字体。','Font unavailable. Check your connection or select a font under Import files.'],
  replace:['重新导入','Replace files'],purge:['清理未完成的下载','Clear partial downloads'],
  stored:['两版共用相同的文件。移除时仅清理浏览器缓存，不会删除本机原文件。','Identical files are shared. Removing a game only clears browser data.'],
  remove:['移除','Remove'],confirm:['确认移除本浏览器中该版本的资源？','Remove these game files from this browser?'],
  inUse:['其他标签页正在下载，请稍后再清理。','A download is active in another tab. Try again later.'],
  cleared:['已清理未完成的下载。','Partial downloads cleared.'],files:['个文件','files'],
  missing:['缺少游戏资源','Missing game files'],duplicate:['有重名文件，请选择同一套资源。','Duplicate files. Choose a single installation.'],
  checksum:['下载校验失败，请重新下载。','Checksum mismatch. Download the pack again.'],
  catalog:['默认地址配置错误，请改用本地导入。','Invalid catalog. Please import local files.'],
  network:['下载失败。请检查网络和跨域权限，也可单独下载 ZIP 后从本地导入。','Download failed. Check the network and CORS settings, or download the ZIP separately and import it.'],
  range:['下载内容不完整，请清理未完成的下载并重试。','Incomplete download. Clear partial downloads and retry.'],
  url:['请填写有效的 HTTPS 直链。','Enter a valid HTTPS URL.'],
  storage:['浏览器存储不可用，可临时导入本地文件。','Storage unavailable. You can still import local files for this session.'],
  quota:['存储空间不足，请清理空间或临时导入本地文件。','Storage full. Free space or import files without saving.'],
  zipInvalid:['ZIP 文件损坏或不完整。','Damaged or incomplete ZIP.'],
  zipUnsupported:['无法读取此类 ZIP，请在本机解压后选择游戏目录。','Unsupported ZIP. Extract it locally and select the game folder.'],
  limit:['文件过大或数量过多。','Too many files or file too large.'],
  verifyFailed:['无法启动校验，请重试。','Verification failed to start. Try again.'],
  screen:['游戏画面','Game screen'],
  fullError:['浏览器未允许切换全屏。','Your browser did not allow fullscreen.'],
  back:['返回游戏','Back to game'],close:['关闭','Close'],
  blocked:['浏览器未打开新窗口，请点击下方网址。','Click below to open the website.'],
  stalled:['游戏线程失去响应，请重新启动游戏。','The game stopped responding. Please restart the game.'],
  displayError:['无法显示游戏画面。','Could not display the game.'],
  worker:['未能启动游戏线程。','Could not start the game worker.'],
  failed:['游戏加载失败','Game load failed'],quit:['已退出游戏。','Game closed.']
};
export function language(requested, saved, languages) {
  if (['zh','en'].includes(requested)) return requested;
  if (['zh','en'].includes(saved)) return saved;
  return /^zh\b/i.test(languages?.[0] || '') ? 'zh' : 'en';
}
export const translate = locale => key => words[key]?.[locale === 'zh' ? 0 : 1] || key;
const $ = selector => document.querySelector(selector);
const read = key => { try { return localStorage.getItem('rera21.'+key); } catch { return null; } };
const remember = (key,value) => { try { localStorage.setItem('rera21.'+key,value); } catch {} };
const mib = n => (n / 1048576).toFixed(1) + ' MiB';
const variants = ['ra2','yuri'];
const managed = () => location.hostname === 'rera21.invalid';

async function options() {
  if (managed()) return {};
  try {
    const response = await fetch('/launcher.json',{cache:'no-store',credentials:'omit',signal:AbortSignal.timeout(8000)});
    if (response.ok && response.headers.get('content-type')?.includes('application/json')) return await response.json();
  } catch { /* Local deployments and offline browsers can import files directly. */ }
  return {};
}

async function gameFont(font, signal) {
  if ($('#font').files.length) return $('#font').files[0];
  if (!font) throw Object.assign(Error('Missing font'),{code:'fontError'});
  try {
    const url = new URL(font.path,location.origin);
    if (url.origin !== location.origin) throw Error('Unexpected font source');
    const cache = await globalThis.caches?.open('rera21-fonts-v1').catch(()=>null);
    const key = new URL(url);
    key.searchParams.set('integrity',font.integrity);
    let response = await cache?.match(key);
    if (!response) {
      response = await fetch(url,{signal,integrity:font.integrity,credentials:'omit'});
      if (!response.ok) throw Error('Font unavailable');
      await cache?.put(key,response.clone()).catch(()=>{});
    }
    return new File([await response.blob()],font.name);
  } catch(e) {
    signal.throwIfAborted();
    throw Object.assign(new Error('Font load failed',{cause:e}),{code:'fontError'});
  }
}

// A long import can outlast the browser's user activation. Open the audio
// device on launch, before the first await. A file drop or an interruption
// may still require a subsequent gesture on the canvas.
export function openAudio(canvas, signal) {
  const Context = globalThis.AudioContext || globalThis.webkitAudioContext;
  if (!Context) return;
  let audio;
  try {
    audio = new Context();
  } catch {
    // A missing audio device must not prevent starting the game.
    return;
  }
  function resume() {
    if (audio.state === 'suspended' || audio.state === 'interrupted') {
      audio.resume().catch(() => {}); // Retry on the next user gesture.
    }
  }
  for (const event of ['pointerdown', 'touchend', 'keydown']) {
    canvas.addEventListener(event, resume, { signal, passive: true });
  }
  signal.addEventListener('abort', () => {
    audio.onstatechange = null;
    if (audio.state !== 'closed') audio.close().catch(() => {});
  }, { once: true });
  resume();
  return audio;
}

export async function launcher(start) {
  const q = new URLSearchParams(location.search);
  const initial = q.get('game') || read('game');
  let profile = initial === 'yuri' ? 'yuri':'ra2';
  let direct = (q.get('start') || read('start')) === 'battle';
  let locale = language(q.get('lang'),read('language'),navigator.languages);
  let t = translate(locale);
  const panel = $('#settings'), error = $('#mount-error'), progress = $('#progress');
  const body = $('#launcher'), status = $('output'), toast = $('#saving');
  let catalogReady = false, catalog = {}, available = [], pending, saving, warning, fontProblem = false;
  const preset = () => catalog.packs?.[profile];
  const installed = id => available.find(x=>x.profile===id);
  function displayError(e) {
    if (e.name==='AbortError') return t('interrupted');
    if (e.name==='QuotaExceededError') return t('quota');
    if (e.code==='missing') return t('missing')+' · '+e.files.join(', ');
    if (words[e.code]) return t(e.code);
    return t('failed')+' · '+String(e.message || e).slice(0,300);
  }
  function draw() {
    document.documentElement.lang = locale === 'zh' ? 'zh-Hans':'en';
    document.querySelectorAll('[data-text]').forEach(el=>el.textContent=t(el.dataset.text));
    document.querySelectorAll('[data-label]').forEach(el=>el.setAttribute('aria-label',t(el.dataset.label)));
    for(const id of [...variants,'zh','en','menu','battle']) {
      $('#'+id).setAttribute('aria-pressed',String([locale,profile,direct?'battle':'menu'].includes(id)));
    }
    for(const id of variants) {
      const info = catalog.packs?.[id];
      const badge = $('#'+id+' .badge');
      badge.textContent = installed(id) ? t('ready') : info ? mib(info.bytes) : t('empty');
      badge.classList.toggle('ready',!!installed(id));
    }
    const ready=installed(profile), spec=preset();
    $('#play-label').textContent = t(ready?'play':spec?'get':'import');
    $('#hint').textContent = t(ready?'restart':spec?'hint':'own') +
        (!ready && spec && profile==='yuri' ? ' '+t('both'):'');
    $('#sources').hidden = managed();
    $('#license').hidden = !catalog.license;
    if (catalog.license) $('#license').href = catalog.license;
    $('#font-panel').hidden = !!catalog.fonts && !fontProblem;
    $('#pick-folder').hidden = managed() || !('webkitdirectory' in $('#folder'));
  }
  function select(which) {
    if (pending) return;
    if (variants.includes(which)) profile=which;
    else if (which==='menu' || which==='battle') direct=which==='battle';
    else { locale=which; t=translate(locale); remember('language',locale); }
    remember('game',profile);
    remember('start',direct?'battle':'menu');
    if (!managed()) {
      const url=new URL(location.href);
      url.searchParams.set('game',profile);
      url.searchParams.set('start',direct?'battle':'menu');
      url.searchParams.set('lang',locale);
      history.replaceState(null,'',url);
    }
    error.hidden=true;
    draw();
  }
  for(const id of [...variants,'zh','en','menu','battle']) $('#'+id).onclick=()=>select(id);
  const busy = value => {
    document.querySelectorAll('#launcher button:not(#cancel)').forEach(btn=>btn.disabled=value);
    $('#play').hidden=value;
    progress.hidden=!value;
  };
  let last=0, awaitingFont;
  function report(key,n=0,total=0) {
    const now=performance.now();
    if(n && n!==total && now-last<75) return;
    last=now;
    const meter=$('progress');
    if(total) meter.value=n/total;
    else meter.removeAttribute('value');
    $('#progress span').textContent=t(key)+(total?' '+Math.floor(n/total*100)+'%':n?' '+mib(n):'');
  }
  async function refresh() {
    available = await listLibrary().catch(()=>[]);
    draw();
  }
  const inlineError = message => {
    const box=$('#settings .warning');
    box.textContent=message;
    box.hidden=false;
  };
  async function manage() {
    await refresh();
    const storage=$('#storage');
    storage.replaceChildren();
    for (const id of variants) {
      const rec=installed(id),row=document.createElement('div'),info=document.createElement('div');
      row.className='storage-row';
      const name=document.createElement('strong'),size=document.createElement('span');
      name.textContent=t(id);
      size.textContent=rec ? rec.count+' '+t('files')+' · '+mib(rec.bytes) : t('empty');
      info.append(name,size);
      row.append(info);
      if (rec) {
        const remove=document.createElement('button');
        remove.textContent=t('remove');
        remove.onclick=async()=>{
          if(!confirm(t(id)+' · '+t('confirm'))) return;
          try {await clearProfile(id); await manage();}
          catch {inlineError(t('storage'));}
        };
        row.append(remove);
      }
      storage.append(row);
    }
  }
  function updateLink() {
    const link=$('#download');
    try {link.href=httpsURL($('#url').value);link.hidden=false;}
    catch {link.removeAttribute('href');link.hidden=true;}
  }
  function open(which) {
    $('#settings .warning').hidden=true;
    $('#dialog-title').textContent=t(profile)+' · '+t(which);
    $('#import-panel').hidden=which!=='import';
    $('#management').hidden=which!=='manage';
    $('#source-panel').hidden=which!=='sources';
    if(which==='manage') manage();
    if(which==='sources') {$('#url').value=preset()?.url||'';updateLink();}
    if(!panel.open) panel.showModal();
  }
  function stop(message) {
    pending?.abort();
    pending=null;
    body.hidden=false;
    status.hidden=true;
    document.title='RERA21 · Web';
    error.textContent=message||'';
    error.hidden=!message;
    Promise.resolve(saving).then(refresh).finally(()=>busy(false));
  }
  function store(files, id) {
    toast.textContent=t('saving');
    toast.hidden=false;
    saving=saveProfile(files,id).catch(e=>{
      warning=t(e.name==='QuotaExceededError'?'quota':'storage');
      toast.textContent=warning;
    }).finally(()=>{
      toast.hidden=!warning;
      if(warning) setTimeout(()=>{if(!saving) toast.hidden=true;},5500);
      saving=null;
    });
  }
  // A touch on a hybrid device takes precedence over its attached mouse.
  let mouse = matchMedia('(any-pointer: fine)').matches;
  document.addEventListener('pointerdown', e => { mouse = e.pointerType === 'mouse'; }, true);
  async function play({files, source}={}) {
    if (pending || saving || !catalogReady) return;
    if (!files && !source && !installed(profile) && !preset()) return open('import');
    if ((!catalog.fonts || fontProblem) && !$('#font').files.length) {
      open('import');
      awaitingFont={files,source};
      inlineError(t('fontError'));
      return;
    }
    panel.close();
    const canvas = $('canvas');
    const lock = createLock(canvas);
    if (direct && mouse && document.hasFocus()) lock.prime();
    pending=new AbortController();
    const {signal}=pending;
    busy(true);error.hidden=true;warning=null;
    try {
      const audio = openAudio(canvas, signal);
      let mount, save=false;
      report('font');
      // Mixed-language archives need a font covering both scripts.
      const font=await gameFont(catalog.fonts?.[locale==='en' && preset()?.script==='latin' && !files?'latin':'cjk'],signal);
      const unpack = items=>importFiles(items,profile,{signal,save:false,onProgress:({loaded,total})=>report('unpack',loaded,total)});
      if(files) {
        save=$('#save').checked;
        report('unpack');
        mount=await unpack(files);
      } else if(!source && installed(profile)) {
        report('launch');
        mount=await cachedFiles(profile);
        if(!mount.length) throw Object.assign(Error(),{code:'storage'});
      } else {
        const spec=source || packageSpec(preset().url,preset());
        save=true;
        try {mount=await download(spec,profile,signal,report,file=>unpack([file]));}
        catch(e) {
          signal.throwIfAborted();
          if(e.code || e.name==='QuotaExceededError') throw e;
          throw Object.assign(new Error(),{code:'network'});
        }
      }
      signal.throwIfAborted();
      report('launch');
      const id=profile;
      await start({files:mount,font,profile,direct,locale,t,mouse,lock,audio,stop,signal,prepared:()=>{
        body.hidden=true;status.textContent=t('launch');status.hidden=false;
      },ready:()=>{
        if(save) store(mount,id);
      }});
    } catch(e) {
      lock.dispose();
      if (e.code==='fontError') fontProblem=true;
      await refresh();
      stop(displayError(e));
      if (e.code==='fontError') {
        open('import');
        awaitingFont={files,source};
        inlineError(t('fontError'));
      }
    }
  }
  $('#play').onclick=()=>play();
  $('#local').onclick=$('#replace').onclick=()=>open('import');
  $('#manage').onclick=()=>open('manage');
  $('#sources').onclick=()=>open('sources');
  $('#cancel').onclick=()=>pending?.abort();
  $('#close').onclick=()=>panel.close();
  panel.onclose=()=>{if (!panel.open) awaitingFont=null;};
  $('#font').onchange=()=>{
    if (awaitingFont && $('#font').files.length) {
      const request=awaitingFont;
      awaitingFont=null;
      play(request);
    }
  };
  $('#url').oninput=updateLink;
  $('#paste').onclick=async()=>{
    try {$('#url').value=await navigator.clipboard.readText();updateLink();}
    catch {inlineError(t('clipboard'));}
  };
  $('#restore').onclick=()=>{$('#url').value=preset()?.url||'';updateLink();};
  $('#fetch').onclick=()=>{
    try {play({source:packageSpec($('#url').value,preset())});}
    catch(e) {inlineError(displayError(e));}
  };
  $('#purge').onclick=async()=>{
    try {
      await clearDownloads();
      inlineError(t('cleared'));
    } catch (e) {inlineError(t(e.code==='inUse'?'inUse':'storage'));}
  };
  for(const id of ['files','folder']) {
    const el=$('#'+id);
    $(id==='files'?'#pick':'#pick-folder').onclick=()=>el.click();
    el.onchange=()=>{
      const files=Array.from(el.files);
      el.value='';
      if(files.length) play({files});
    };
  }
  body.ondragover=e=>e.preventDefault();
  body.ondrop=e=>{
    e.preventDefault();
    if(!panel.open && e.dataTransfer.files.length) play({files:Array.from(e.dataTransfer.files)});
  };
  window.addEventListener('pageshow',()=>{if(!pending) refresh();});
  busy(true);
  report('loading');
  $('#cancel').hidden=true;
  draw();
  catalog=await options();
  catalogReady=true;
  await refresh();
  busy(false);
  $('#cancel').hidden=false;
  if(!managed() && 'serviceWorker' in navigator && location.pathname==='/') {
    navigator.serviceWorker.register(new URL('./offline.mjs',import.meta.url),{scope:'/',type:'module'}).catch(()=>{});
  }
}
