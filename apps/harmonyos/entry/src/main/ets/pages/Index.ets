import { webview } from '@kit.ArkWeb';
import { picker } from '@kit.CoreFileKit';
import { common } from '@kit.AbilityKit';
import { HOME, POLICY, isPage, mimeType, resourceName } from './Origin';

@Entry
@Component
struct Index {
  private controller: webview.WebviewController = new webview.WebviewController();
  private handler: webview.WebSchemeHandler = new webview.WebSchemeHandler();
  @State private failed: boolean = false;
  private attached: boolean = false;
  private choosing: boolean = false;

  onPageShow(): void {
    if (this.attached) this.controller.onActive();
  }

  onPageHide(): void {
    if (this.attached) this.controller.onInactive();
  }

  aboutToDisappear(): void {
    this.attached = false;
  }

  private async serve(request: webview.WebSchemeHandlerRequest, stream: webview.WebResourceHandler): Promise<void> {
    const url = request.getRequestUrl();
    const name = resourceName(request.getRequestMethod(), url);
    const context = this.getUIContext().getHostContext();
    let data: Uint8Array | undefined;
    if (name && context) {
      try {
        data = await context.resourceManager.getRawFileContent('play/' + name);
      } catch {
        console.error('Missing packaged Web client resource: ' + name);
      }
    }
    if (name && !data && this.attached) this.failed = true;
    const response = new webview.WebSchemeHandlerResponse();
    response.setUrl(url);
    response.setStatus(data ? 200 : 404);
    response.setStatusText(data ? 'OK' : 'Not Found');
    const mime = data ? mimeType(name) : 'text/plain';
    response.setMimeType(mime);
    response.setHeaderByName('Content-Type', mime, true);
    response.setHeaderByName('Content-Security-Policy', POLICY, true);
    response.setHeaderByName('X-Content-Type-Options', 'nosniff', true);
    response.setHeaderByName('Cache-Control', 'no-store', true);
    if (name !== 'client_bg.wasm') response.setEncoding('utf-8');
    stream.didReceiveResponse(response);
    if (data) {
      const body = data.byteLength === data.buffer.byteLength ? data.buffer : data.slice().buffer;
      stream.didReceiveResponseBody(body as ArrayBuffer);
    }
    stream.didFinish();
  }

  private connect(): void {
    this.handler.onRequestStart((req: webview.WebSchemeHandlerRequest, stream: webview.WebResourceHandler) => {
      // Navigation may cancel a pending read and invalidate the response handle.
      this.serve(req, stream).catch(() => {
        console.warn('ArkWeb resource request ended early');
      });
      return true;
    });
    try {
      this.controller.setWebSchemeHandler('https', this.handler);
      this.attached = true;
      // The first request needs the same local handler as every worker import.
      this.controller.loadUrl(HOME);
    } catch {
      this.failed = true;
    }
  }

  private async selectFiles(event: OnShowFileSelectorEvent): Promise<void> {
    const page = this.controller.getUrl();
    const mode = event.fileSelector.getMode();
    const multiple = mode === FileSelectorMode.FileOpenMultipleMode;
    if (this.choosing || !isPage(page) || (!multiple && mode !== FileSelectorMode.FileOpenMode)) {
      event.result.handleFileList([]);
      return;
    }
    this.choosing = true;
    let files: string[] = [];
    try {
      const context = this.getUIContext().getHostContext() as common.UIAbilityContext;
      const options = new picker.DocumentSelectOptions();
      options.maxSelectNumber = multiple ? 500 : 1;
      options.fileSuffixFilters = multiple ? ['Game files|.mix,.bik,.txt,.zip'] : ['Fonts|.ttf,.ttc,.otf,.otc'];
      const selected = await new picker.DocumentViewPicker(context).select(options);
      if (this.attached && this.controller.getUrl() === page) files = selected;
    } catch {
      // Cancellation and denied access both resolve this input with no files.
    } finally {
      this.choosing = false;
    }
    event.result.handleFileList(files);
  }

  build() {
    Stack() {
      Web({ src: '', controller: this.controller })
        .width('100%')
        .height('100%')
        .backgroundColor(Color.Black)
        .javaScriptAccess(true)
        .domStorageAccess(true)
        .fileAccess(false)
        .multiWindowAccess(false)
        .zoomAccess(false)
        .mixedMode(MixedMode.None)
        .onControllerAttached(() => this.connect())
        .onErrorReceive((event) => {
          if (event.request.isMainFrame()) this.failed = true;
        })
        .onLoadIntercept((event) => !isPage(event.data.getRequestUrl()))
        .onPermissionRequest((event) => event.request.deny())
        .onShowFileSelector((event) => {
          this.selectFiles(event).catch(() => {
            console.warn('ArkWeb file selection ended early');
          });
          return true;
        })
      if (this.failed) {
        Text('Unable to load the packaged RERA21 client. Run prepare.mjs and rebuild the app.')
          .fontColor(Color.White)
          .backgroundColor(Color.Black)
          .padding(18)
      }
    }
    .width('100%')
    .height('100%')
    .backgroundColor(Color.Black)
  }
}
