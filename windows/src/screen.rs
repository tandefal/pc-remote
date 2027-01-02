//! Экран компьютера на телефоне: картинка выбранного монитора и ввод с телефона в одном двустороннем соединении.
//! Захват и кодек H.264 — средства самой Windows, своих библиотек программа не несёт.
//!
//! Каждое сообщение начинается с длины (4 байта, старший первый). От телефона приходит JSON, см. [`Message`].
//! Телефону уходит байт вида и содержимое: [`STATE`] — JSON о мониторах, [`VIDEO`] — кадр H.264 (Annex B).
//! Телефон подтверждает каждое сообщение: по подтверждениям видно и скорость связи, и то, что она вообще есть.

use crate::{
    Core,
    input::{self, Button, Mouse},
};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::VecDeque,
    mem::{ManuallyDrop, size_of},
    ptr, slice,
    sync::{
        Arc, Once,
        atomic::{AtomicU32, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::mpsc,
    time::{sleep, timeout},
};
use windows::{
    Graphics::{
        Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession},
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
    },
    Win32::{
        Foundation::{HMODULE, LPARAM, RECT},
        Graphics::{
            Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP},
            Direct3D11::{
                D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION,
                D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
            },
            Dxgi::IDXGIDevice,
            Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW},
        },
        Media::MediaFoundation::{
            CLSID_MSH264EncoderMFT, CODECAPI_AVEncCommonRateControlMode, CODECAPI_AVEncMPVGOPSize, CODECAPI_AVLowLatencyMode, ICodecAPI, IMFSample,
            IMFTransform, MF_E_TRANSFORM_NEED_MORE_INPUT, MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE,
            MF_MT_MAJOR_TYPE, MF_MT_MPEG2_PROFILE, MF_MT_SUBTYPE, MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_YUV_MATRIX, MF_VERSION, MFCreateMediaType,
            MFCreateMemoryBuffer, MFCreateSample, MFMediaType_Video, MFNominalRange_16_235, MFSTARTUP_LITE, MFShutdown, MFStartup,
            MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, MFT_OUTPUT_DATA_BUFFER, MFVideoFormat_H264, MFVideoFormat_NV12, MFVideoInterlace_Progressive,
            MFVideoTransferMatrix_BT709, eAVEncCommonRateControlMode_CBR, eAVEncH264VProfile_Main,
        },
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoIncrementMTAUsage},
            LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
            Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState},
            StationsAndDesktops::{CloseDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, OpenInputDesktop},
            Variant::VARIANT,
            WinRT::{
                Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
                Graphics::Capture::IGraphicsCaptureItemInterop,
            },
        },
        UI::WindowsAndMessaging::MONITORINFOF_PRIMARY,
    },
    core::{BOOL, Interface, Result, factory, w},
};

const STATE: u8 = 0;
const VIDEO: u8 = 1;
const MAX_MESSAGE: u32 = 4096;
/// Не чаще тридцати кадров в секунду.
const FRAME: Duration = Duration::from_millis(33);
/// Если подтверждения нет дольше, новые кадры не снимаются: на медленной связи картинка реже, но не отстаёт.
const LAG: Duration = Duration::from_millis(300);
/// Столько раз повторяется последний кадр. Декодеры некоторых телефонов показывают кадр, только когда пришли следующие,
/// и без повторов последнее изменение на экране осталось бы невидимым.
const REPEATS: u32 = 6;
const HEARTBEAT: Duration = Duration::from_secs(2);
/// Телефон замолчал: сеанс закрывается, а кнопки мыши, которые он держал, отпускаются.
const SILENCE: Duration = Duration::from_secs(10);

/// Что присылает телефон.
#[derive(Deserialize, Debug, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase")]
enum Message {
    /// Курсор — в точку монитора: доли ширины и высоты.
    Move {
        x: f64,
        y: f64,
    },
    Button {
        button: Button,
        down: bool,
    },
    DoubleClick,
    Keys {
        keys: Vec<String>,
    },
    /// Стереть знаки перед курсором и набрать текст.
    Text {
        #[serde(default)]
        erase: u16,
        text: String,
    },
    Monitor {
        id: String,
    },
    /// Сообщение компьютера дошло.
    Shown,
}

/// Общее для соединения и потока захвата.
#[derive(Default)]
struct Control {
    /// Какой монитор выбран; `None` — основной.
    wanted: Mutex<Option<String>>,
    /// Где на рабочем столе показанный монитор.
    area: Mutex<Option<RECT>>,
    shown: AtomicU32,
}

#[derive(Clone, PartialEq, Serialize)]
struct Monitor {
    id: String,
    name: String,
    primary: bool,
    #[serde(skip)]
    handle: isize,
    #[serde(skip)]
    area: RECT,
}

/// Ведёт один сеанс, пока телефон подключён и доступ не отозван.
pub async fn session(core: Arc<Core>, device: String, stream: impl AsyncRead + AsyncWrite) {
    let (mut reader, mut writer) = tokio::io::split(stream);
    let (sender, mut ready) = mpsc::channel(1);
    let control = Arc::new(Control::default());
    let worker = control.clone();
    thread::spawn(move || capture(&worker, &sender));

    let input = async {
        let mut mouse = Mouse::default();
        while let Ok(Ok(length @ 1..=MAX_MESSAGE)) = timeout(SILENCE, reader.read_u32()).await {
            let mut body = vec![0; length as usize];
            if reader.read_exact(&mut body).await.is_err() {
                break;
            }
            // Незнакомое сообщение могла прислать более новая версия телефона.
            if let Ok(message) = serde_json::from_slice(&body) {
                apply(message, &control, &mut mouse);
            }
        }
    };
    let output = async {
        while let Some(message) = ready.recv().await {
            let message: Vec<u8> = message;
            if writer.write_all(&message).await.is_err() || writer.flush().await.is_err() {
                break;
            }
        }
    };
    let access = async {
        while core.store.get().devices.iter().any(|d| d.id == device) {
            sleep(HEARTBEAT).await;
        }
    };
    tokio::select! {
        () = input => {}
        () = output => {}
        () = access => {}
    }
}

fn apply(message: Message, control: &Control, mouse: &mut Mouse) {
    match message {
        Message::Move { x, y } => {
            if let Some(area) = *control.area.lock() {
                mouse.move_to(area, x, y);
            }
        }
        Message::Button { button, down } => mouse.press(button, down),
        Message::DoubleClick => mouse.double_click(),
        Message::Keys { keys } => input::keys(&keys),
        Message::Text { erase, text } => input::text(erase, &text),
        Message::Monitor { id } => *control.wanted.lock() = Some(id),
        Message::Shown => {
            control.shown.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Поток захвата: живёт, пока открыто соединение. О сбое сообщает телефону и пробует снова.
fn capture(control: &Control, out: &mpsc::Sender<Vec<u8>>) {
    start_com();
    // Пока на экран смотрят, он не гаснет и компьютер не засыпает. Вместе с потоком это кончается.
    unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED) };
    while !out.is_closed() {
        let monitors = monitors();
        let problem = match show(control, out, &monitors) {
            Ok(()) => continue,
            Err(problem) => problem,
        };
        *control.area.lock() = None;
        if out.blocking_send(state(&monitors, None, Some(&problem))).is_err() {
            break;
        }
        thread::sleep(Duration::from_secs(1));
    }
}

/// COM остаётся включённым до конца работы программы. Иначе он выгрузил бы библиотеку захвата вместе с последним
/// нашим потоком, а её собственные потоки ещё работают, и программа упала бы.
fn start_com() {
    static STARTED: Once = Once::new();
    STARTED.call_once(|| {
        let _ = unsafe { CoIncrementMTAUsage() };
    });
}

/// Показывает выбранный монитор, пока не выберут другой, не изменится его размер или не закроется соединение.
fn show(control: &Control, out: &mpsc::Sender<Vec<u8>>, monitors: &[Monitor]) -> std::result::Result<(), String> {
    const PROTECTED: &str = "Windows показывает экран блокировки или запрос прав администратора. Телефону он недоступен: \
                             подтвердите его на компьютере.";
    let failed = |error: windows::core::Error| format!("Не удалось показать экран: {}", error.message());
    if is_protected() {
        return Err(PROTECTED.into());
    }
    let wanted = control.wanted.lock().clone();
    let chosen = monitors.iter().find(|m| Some(&m.id) == wanted.as_ref()).or_else(|| monitors.iter().find(|m| m.primary));
    let monitor = chosen.ok_or("К компьютеру не подключён ни один монитор.")?;
    let mut source = open(monitor).map_err(failed)?;
    let (width, height) = source.size();
    let mut encoder = Encoder::new(width, height)?;
    *control.area.lock() = Some(monitor.area);
    let described = state(monitors, Some((&monitor.id, width, height)), None);
    control.shown.store(0, Ordering::Relaxed);
    // Когда ушло каждое сообщение, которое телефон ещё не подтвердил.
    let mut sent = VecDeque::new();
    let send = |sent: &mut VecDeque<Instant>, message| {
        sent.push_back(Instant::now());
        out.blocking_send(message).is_ok()
    };
    if !send(&mut sent, described.clone()) {
        return Ok(());
    }

    let (mut picture, mut repeats) = (vec![0; width * height * 3 / 2], 0);
    let (mut last, mut told) = (None::<Instant>, Instant::now());
    while !out.is_closed() && *control.wanted.lock() == wanted {
        if told.elapsed() > HEARTBEAT {
            if is_protected() {
                return Err(PROTECTED.into());
            }
            // Монитор подключили, отключили или сменили разрешение: начинаем заново.
            if self::monitors() != monitors || !send(&mut sent, described.clone()) {
                return Ok(());
            }
            told = Instant::now();
        }
        for _ in 0..control.shown.swap(0, Ordering::Relaxed) {
            sent.pop_front();
        }
        let behind = sent.front().is_some_and(|at: &Instant| at.elapsed() > LAG);
        if behind || last.is_some_and(|last| last.elapsed() < FRAME) {
            thread::sleep(Duration::from_millis(3));
            continue;
        }
        if source.read(&mut picture).map_err(failed)? {
            repeats = REPEATS;
        } else if last.is_none() || repeats == 0 {
            thread::sleep(Duration::from_millis(6));
            continue;
        } else {
            repeats -= 1;
        }
        last = Some(Instant::now());
        let frame = encoder.encode(&picture).map_err(failed)?;
        // Кодек вправе пропустить кадр, который ничего не меняет.
        if !frame.is_empty() && !send(&mut sent, message(VIDEO, &frame)) {
            break;
        }
    }
    Ok(())
}

fn message(kind: u8, content: &[u8]) -> Vec<u8> {
    let mut message = Vec::with_capacity(content.len() + 5);
    message.extend((content.len() as u32 + 1).to_be_bytes());
    message.push(kind);
    message.extend(content);
    message
}

/// Новая пара «монитор и размер» означает, что дальше идёт новый поток H.264 и декодер нужно открыть заново.
fn state(monitors: &[Monitor], shown: Option<(&str, usize, usize)>, problem: Option<&str>) -> Vec<u8> {
    let (monitor, width, height) = shown.map_or((None, 0, 0), |(id, width, height)| (Some(id), width, height));
    let state = json!({ "monitors": monitors, "monitor": monitor, "width": width, "height": height, "problem": problem });
    message(STATE, state.to_string().as_bytes())
}

fn monitors() -> Vec<Monitor> {
    #[cfg(test)]
    if let Some(painted) = tests::painted_monitors() {
        return painted;
    }
    unsafe extern "system" fn collect(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
        unsafe { (*(list.0 as *mut Vec<HMONITOR>)).push(monitor) };
        true.into()
    }
    let mut handles = Vec::<HMONITOR>::new();
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(collect), LPARAM(&raw mut handles as isize)) };
    let mut monitors: Vec<Monitor> = handles
        .into_iter()
        .filter_map(|handle| {
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            unsafe { GetMonitorInfoW(handle, (&raw mut info).cast::<MONITORINFO>()) }.ok().ok()?;
            let length = info.szDevice.iter().position(|&c| c == 0).unwrap_or(info.szDevice.len());
            Some(Monitor {
                id: String::from_utf16_lossy(&info.szDevice[..length]),
                name: String::new(),
                primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
                handle: handle.0 as isize,
                area: info.monitorInfo.rcMonitor,
            })
        })
        .collect();
    // Порядок как в параметрах Windows: \\.\DISPLAY1, \\.\DISPLAY2…
    monitors.sort_by_key(|m| (m.id.len(), m.id.clone()));
    for (index, monitor) in monitors.iter_mut().enumerate() {
        monitor.name = format!("Монитор {}", index + 1);
    }
    monitors
}

/// Экран блокировки и запрос прав администратора живут на отдельном рабочем столе: обычным программам он закрыт.
fn is_protected() -> bool {
    match unsafe { OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS) } {
        Ok(desktop) => {
            let _ = unsafe { CloseDesktop(desktop) };
            false
        }
        Err(_) => true,
    }
}

/// Откуда берётся картинка: монитор, а в тестах с настоящим телефоном — нарисованный экран.
trait Picture {
    /// Размер картинки для телефона: чётный, как требует H.264.
    fn size(&self) -> (usize, usize);
    /// Кладёт в `picture` самый свежий кадр в NV12; `false`, если экран не менялся.
    fn read(&mut self, picture: &mut [u8]) -> Result<bool>;
}

fn open(monitor: &Monitor) -> Result<Box<dyn Picture>> {
    #[cfg(test)]
    if let Some(painted) = tests::painted(monitor) {
        return Ok(Box::new(painted));
    }
    let item: GraphicsCaptureItem =
        unsafe { factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?.CreateForMonitor(HMONITOR(monitor.handle as *mut _)) }?;
    Ok(Box::new(Source::new(&item)?))
}

/// Картинка монитора от Windows Graphics Capture: вместе с курсором, с учётом поворота и HDR.
struct Source {
    context: ID3D11DeviceContext,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    /// Копия кадра, которую может читать процессор.
    copy: ID3D11Texture2D,
    width: usize,
    height: usize,
    /// Во сколько раз уменьшается картинка: 4K телефону не нужен, а кодек и связь он нагружает вчетверо.
    shrink: usize,
}

impl Source {
    fn new(item: &GraphicsCaptureItem) -> Result<Self> {
        let (device, context) = device()?;
        let size = item.Size()?;
        let (width, height) = (size.Width as usize, size.Height as usize);
        let pool = unsafe {
            let direct: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&device.cast::<IDXGIDevice>()?)?.cast()?;
            Direct3D11CaptureFramePool::CreateFreeThreaded(&direct, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, size)?
        };
        let session = pool.CreateCaptureSession(item)?;
        // Жёлтую рамку вокруг монитора умеет убрать только Windows 11.
        let _ = session.SetIsBorderRequired(false);
        let description = D3D11_TEXTURE2D_DESC {
            Width: width as u32,
            Height: height as u32,
            MipLevels: 1,
            ArraySize: 1,
            Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..Default::default()
        };
        let mut copy = None;
        unsafe { device.CreateTexture2D(&description, None, Some(&mut copy)) }?;
        session.StartCapture()?;
        let shrink = if width > 4096 || height > 2304 || width * height > 6_000_000 { 2 } else { 1 };
        Ok(Self { context, pool, session, copy: copy.expect("текстура создана"), width, height, shrink })
    }
}

impl Picture for Source {
    fn size(&self) -> (usize, usize) {
        ((self.width / self.shrink) & !1, (self.height / self.shrink) & !1)
    }

    fn read(&mut self, picture: &mut [u8]) -> Result<bool> {
        let mut latest = None;
        loop {
            match self.pool.TryGetNextFrame() {
                Ok(frame) => latest = Some(frame),
                // Пустой ответ без ошибки: новых кадров нет.
                Err(error) if error.code().is_ok() => break,
                Err(error) => return Err(error),
            }
        }
        let Some(frame) = latest else { return Ok(false) };
        let (width, height) = self.size();
        unsafe {
            let texture: ID3D11Texture2D = frame.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface()?;
            self.context.CopyResource(&self.copy, &texture);
            frame.Close()?;
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(&self.copy, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let stride = mapped.RowPitch as usize;
            nv12(slice::from_raw_parts(mapped.pData.cast(), stride * self.height), stride, self.shrink, width, height, picture);
            self.context.Unmap(&self.copy, 0);
        }
        Ok(true)
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

fn device() -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let create = |kind| {
        let (mut device, mut context) = (None, None);
        unsafe {
            D3D11CreateDevice(
                None,
                kind,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }?;
        Ok((device.expect("устройство создано"), context.expect("контекст создан")))
    };
    create(D3D_DRIVER_TYPE_HARDWARE).or_else(|_: windows::core::Error| create(D3D_DRIVER_TYPE_WARP))
}

/// BGRA в NV12 с цветами BT.709: яркость каждого пикселя и общий цвет на квадрат два на два.
/// При `shrink` = 2 картинка вдвое меньше, и за пиксель отвечает такой же квадрат исходной.
fn nv12(source: &[u8], stride: usize, shrink: usize, width: usize, height: usize, out: &mut [u8]) {
    let (luma, chroma) = out.split_at_mut(width * height);
    let row = |y: usize| source[y * stride..][..width * shrink * 4].as_chunks::<4>().0;
    let bright = |b: u32, g: u32, r: u32, shift: u32| ((47 * r + 157 * g + 16 * b + (4224 << shift)) >> (8 + shift)) as u8;
    for (y, out) in luma.chunks_exact_mut(width).enumerate() {
        if shrink == 1 {
            for (&[b, g, r, _], out) in row(y).iter().zip(out) {
                *out = bright(b.into(), g.into(), r.into(), 0);
            }
        } else {
            let (top, bottom) = (row(2 * y).as_chunks::<2>().0, row(2 * y + 1).as_chunks::<2>().0);
            for ((top, bottom), out) in top.iter().zip(bottom).zip(out) {
                let sum = |c: usize| u32::from(top[0][c]) + u32::from(top[1][c]) + u32::from(bottom[0][c]) + u32::from(bottom[1][c]);
                *out = bright(sum(0), sum(1), sum(2), 2);
            }
        }
    }
    // Цвету хватает двух строк из каждых двух или четырёх: глаз видит его вчетверо грубее яркости.
    for (y, out) in chroma.chunks_exact_mut(width).enumerate() {
        let (top, bottom) = (row(2 * shrink * y), row(2 * shrink * y + shrink));
        for ((top, bottom), out) in top.chunks_exact(2 * shrink).zip(bottom.chunks_exact(2 * shrink)).zip(out.as_chunks_mut::<2>().0) {
            let sum = |c: usize| i32::from(top[0][c]) + i32::from(top[shrink][c]) + i32::from(bottom[0][c]) + i32::from(bottom[shrink][c]);
            let (b, g, r) = (sum(0), sum(1), sum(2));
            out[0] = ((112 * b - 87 * g - 25 * r + (128 << 10) + 512) >> 10) as u8;
            out[1] = ((112 * r - 102 * g - 10 * b + (128 << 10) + 512) >> 10) as u8;
        }
    }
}

/// Кодек H.264, встроенный в Windows. Работает на процессоре: около 4 мс на кадр 1920×1080, зато на любой видеокарте.
struct Encoder {
    transform: IMFTransform,
    input: u32,
    output: u32,
    started: Instant,
}

impl Encoder {
    fn new(width: usize, height: usize) -> std::result::Result<Self, String> {
        const NO_CODEC: &str = "В этой редакции Windows нет видеокодека. Установите «Пакет дополнительных компонентов мультимедиа»: \
                                Параметры → Приложения → Дополнительные компоненты.";
        // mfplat.dll подключается при первом вызове (build.rs): в редакциях N её нет, а программа должна работать.
        if unsafe { LoadLibraryExW(w!("mfplat.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.is_err() {
            return Err(NO_CODEC.into());
        }
        Self::open(width as u32, height as u32).map_err(|error| format!("{NO_CODEC} ({})", error.message()))
    }

    fn open(width: u32, height: u32) -> Result<Self> {
        unsafe {
            MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
            let transform: IMFTransform = CoCreateInstance(&CLSID_MSH264EncoderMFT, None, CLSCTX_INPROC_SERVER)?;
            let settings: ICodecAPI = transform.cast()?;
            settings.SetValue(&CODECAPI_AVLowLatencyMode, &VARIANT::from(true))?;
            settings.SetValue(&CODECAPI_AVEncCommonRateControlMode, &VARIANT::from(eAVEncCommonRateControlMode_CBR.0 as u32))?;
            // Опорный кадр нужен только первый: соединение ничего не теряет.
            settings.SetValue(&CODECAPI_AVEncMPVGOPSize, &VARIANT::from(u32::MAX))?;

            let (output, input) = (MFCreateMediaType()?, MFCreateMediaType()?);
            for (kind, format) in [(&output, &MFVideoFormat_H264), (&input, &MFVideoFormat_NV12)] {
                kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                kind.SetGUID(&MF_MT_SUBTYPE, format)?;
                kind.SetUINT64(&MF_MT_FRAME_SIZE, u64::from(width) << 32 | u64::from(height))?;
                kind.SetUINT64(&MF_MT_FRAME_RATE, 30 << 32 | 1)?;
                kind.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                kind.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
                kind.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
            }
            output.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Main.0 as u32)?;
            // Около 4 Мбит/с для 1920×1080.
            output.SetUINT32(&MF_MT_AVG_BITRATE, width * height * 2)?;
            transform.SetOutputType(0, &output, 0)?;
            transform.SetInputType(0, &input, 0)?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            let size = transform.GetOutputStreamInfo(0)?.cbSize;
            Ok(Self { transform, input: width * height * 3 / 2, output: size, started: Instant::now() })
        }
    }

    fn encode(&mut self, picture: &[u8]) -> Result<Vec<u8>> {
        const UNITS: u128 = 100;
        let mut encoded = Vec::new();
        unsafe {
            let sample = sample(self.input)?;
            let buffer = sample.GetBufferByIndex(0)?;
            let mut start = ptr::null_mut();
            buffer.Lock(&mut start, None, None)?;
            slice::from_raw_parts_mut(start, self.input as usize).copy_from_slice(picture);
            buffer.Unlock()?;
            buffer.SetCurrentLength(self.input)?;
            sample.SetSampleTime((self.started.elapsed().as_nanos() / UNITS) as i64)?;
            sample.SetSampleDuration((FRAME.as_nanos() / UNITS) as i64)?;
            self.transform.ProcessInput(0, &sample, 0)?;
            loop {
                let mut output = [MFT_OUTPUT_DATA_BUFFER { pSample: ManuallyDrop::new(Some(self::sample(self.output)?)), ..Default::default() }];
                let result = self.transform.ProcessOutput(0, &mut output, &mut 0);
                let [output] = output;
                let (sample, _events) = (ManuallyDrop::into_inner(output.pSample), ManuallyDrop::into_inner(output.pEvents));
                match result {
                    Ok(()) => {}
                    Err(error) if error.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(encoded),
                    Err(error) => return Err(error),
                }
                let buffer = sample.expect("кодек вернул тот же образец").GetBufferByIndex(0)?;
                let (mut start, mut length) = (ptr::null_mut(), 0);
                buffer.Lock(&mut start, None, Some(&mut length))?;
                encoded.extend_from_slice(slice::from_raw_parts(start, length as usize));
                buffer.Unlock()?;
            }
        }
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        let _ = unsafe { MFShutdown() };
    }
}

fn sample(size: u32) -> Result<IMFSample> {
    unsafe {
        let sample = MFCreateSample()?;
        sample.AddBuffer(&MFCreateMemoryBuffer(size)?)?;
        Ok(sample)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::{fs::File, io::BufReader};

    /// Нарисованные мониторы вместо настоящих: чтобы в тестах с эмулятором на телефон не попал чужой рабочий стол.
    static PAINTED: Mutex<Vec<(Monitor, Vec<u8>)>> = Mutex::new(Vec::new());

    /// Каждый файл PNG становится монитором; стоят они слева направо. Без файлов — два экрана в клетку.
    pub fn paint(files: Option<&str>) {
        let squares = |width: i32, height: i32| {
            let color = |i: i32| if (i % width / 60 + i / width / 60) % 2 == 0 { [120, 90, 40, 255] } else { [150, 120, 60, 255] };
            (width, height, (0..width * height).flat_map(color).collect())
        };
        let screens: Vec<(i32, i32, Vec<u8>)> = match files {
            Some(files) => files.split(';').map(load).collect(),
            None => vec![squares(1920, 1080), squares(1080, 1920)],
        };
        let mut left = 0;
        for (index, (width, height, pixels)) in screens.into_iter().enumerate() {
            let area = RECT { left, top: 0, right: left + width, bottom: height };
            let monitor =
                Monitor { id: format!("painted{index}"), name: format!("Монитор {}", index + 1), primary: index == 0, handle: 0, area };
            PAINTED.lock().push((monitor, pixels));
            left += width;
        }
    }

    fn load(file: &str) -> (i32, i32, Vec<u8>) {
        let mut decoder = png::Decoder::new(BufReader::new(File::open(file).unwrap()));
        decoder.set_transformations(png::Transformations::ALPHA);
        let mut reader = decoder.read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        pixels.as_chunks_mut::<4>().0.iter_mut().for_each(|pixel| pixel.swap(0, 2));
        (info.width as i32, info.height as i32, pixels)
    }

    pub(super) fn painted_monitors() -> Option<Vec<Monitor>> {
        let painted = PAINTED.lock();
        (!painted.is_empty()).then(|| painted.iter().map(|(monitor, _)| monitor.clone()).collect())
    }

    pub(super) struct Painted {
        area: RECT,
        pixels: Vec<u8>,
        cursor: Option<(i32, i32)>,
        fresh: bool,
    }

    pub(super) fn painted(monitor: &Monitor) -> Option<Painted> {
        let painted = PAINTED.lock();
        let (monitor, pixels) = painted.iter().find(|(known, _)| known == monitor)?;
        Some(Painted { area: monitor.area, pixels: pixels.clone(), cursor: None, fresh: true })
    }

    impl Picture for Painted {
        fn size(&self) -> (usize, usize) {
            ((self.area.right - self.area.left) as usize & !1, (self.area.bottom - self.area.top) as usize & !1)
        }

        /// Курсор рисуется там, куда его поставил телефон: красный квадрат с белой каймой.
        fn read(&mut self, picture: &mut [u8]) -> Result<bool> {
            let cursor = input::tests::cursor();
            if !std::mem::take(&mut self.fresh) && cursor == self.cursor {
                return Ok(false);
            }
            self.cursor = cursor;
            let (width, height) = self.size();
            let stride = (self.area.right - self.area.left) as usize * 4;
            let mut pixels = self.pixels.clone();
            if let Some((x, y)) = cursor {
                for dy in -14..=14i32 {
                    for dx in -14..=14i32 {
                        let (x, y) = (x - self.area.left + dx, y + dy);
                        if x >= 0 && y >= 0 && (x as usize) < width && (y as usize) < height {
                            let color = if dx.abs().max(dy.abs()) > 10 { [255, 255, 255, 255] } else { [40, 40, 240, 255] };
                            pixels[y as usize * stride + x as usize * 4..][..4].copy_from_slice(&color);
                        }
                    }
                }
            }
            nv12(&pixels, stride, 1, width, height, picture);
            Ok(true)
        }
    }

    /// Виды частей кадра H.264: 7 и 8 — параметры, 5 — опорный, 1 — разностный.
    pub fn units(frame: &[u8]) -> Vec<u8> {
        frame.windows(4).filter(|bytes| bytes.starts_with(&[0, 0, 1])).map(|bytes| bytes[3] & 31).collect()
    }

    /// Квадраты чистых цветов 8×8 в BGRA.
    fn squares(colors: &[[u8; 3]], rows: usize) -> Vec<u8> {
        let row: Vec<u8> = colors.iter().flat_map(|&[r, g, b]| [b, g, r, 255].repeat(8)).collect();
        row.repeat(rows)
    }

    #[test]
    fn colors_survive_conversion_and_shrinking() {
        let colors = [[255, 0, 0], [0, 255, 0], [0, 0, 255], [255, 255, 255], [0, 0, 0], [128, 128, 128]];
        // BT.709: яркость и два цветовых отклонения каждого цвета.
        let expected = [[63, 102, 240], [173, 42, 26], [32, 240, 118], [235, 128, 128], [16, 128, 128], [126, 128, 128]];
        let source = squares(&colors, 8);
        for shrink in [1, 2] {
            let (width, height) = (48 / shrink, 8 / shrink);
            let mut out = vec![0; width * height * 3 / 2];
            nv12(&source, 48 * 4, shrink, width, height, &mut out);
            for (index, expected) in expected.iter().enumerate() {
                let x = index * 8 / shrink;
                let got = [out[x], out[width * height + x], out[width * height + x + 1]];
                assert!(got.iter().zip(expected).all(|(a, b)| a.abs_diff(*b) <= 2), "{index}: {got:?} вместо {expected:?}, shrink {shrink}");
            }
        }
    }

    /// Захватывает только своё окно: с настоящим рабочим столом цвета сравнивать не с чем.
    #[test]
    fn live_window_keeps_its_colors() {
        use windows::Win32::{
            Foundation::{COLORREF, HWND, LRESULT, WPARAM},
            Graphics::Gdi::CreateSolidBrush,
            UI::WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, RegisterClassW, SW_SHOWNOACTIVATE,
                ShowWindow, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
            },
        };
        unsafe extern "system" fn handle(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        start_com();
        unsafe {
            let paint = CreateSolidBrush(COLORREF(0x00_3C_1E_C8)); // Красный 200, зелёный 30, синий 60
            let class = WNDCLASSW { lpfnWndProc: Some(handle), lpszClassName: w!("PCRemoteColors"), hbrBackground: paint, ..Default::default() };
            RegisterClassW(&class);
            let style = WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
            let window = CreateWindowExW(style, class.lpszClassName, w!(""), WS_POPUP, 40, 40, 160, 120, None, None, None, None).unwrap();
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
            let item: GraphicsCaptureItem = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>().unwrap().CreateForWindow(window).unwrap();
            let mut source = Source::new(&item).unwrap();
            let (width, height) = source.size();
            let mut picture = vec![0; width * height * 3 / 2];
            let started = Instant::now();
            let center = |picture: &[u8]| {
                let chroma = width * height + height / 4 * width + width / 2;
                [picture[height / 2 * width + width / 2], picture[chroma], picture[chroma + 1]]
            };
            while center(&picture) != [75, 125, 201] && started.elapsed() < Duration::from_secs(5) {
                let mut message = MSG::default();
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
                source.read(&mut picture).unwrap();
                thread::sleep(Duration::from_millis(20));
            }
            let _ = DestroyWindow(window);
            assert_eq!((width, height, center(&picture)), (160, 120, [75, 125, 201]));
        }
    }

    #[test]
    fn live_encoder_returns_every_frame_at_once() {
        start_com();
        let (width, height) = (640, 360);
        let mut encoder = Encoder::new(width, height).unwrap();
        let mut picture = vec![128; width * height * 3 / 2];
        for number in 0..90 {
            picture[number * 700..][..300].fill(235);
            let units = units(&encoder.encode(&picture).unwrap());
            // Второго опорного кадра быть не должно: на медленной связи он заметен рывком.
            assert_eq!(units.contains(&7) && units.contains(&8) && units.contains(&5), number == 0, "кадр {number}: {units:?}");
            assert!(number == 0 || units.contains(&1), "кадр {number} задержан: {units:?}");
        }
    }

    /// Сколько стоит секунда движущейся картинки 1920×1080. Запускать в сборке `--release`.
    #[test]
    #[ignore = "замер, а не проверка"]
    fn cost_of_a_moving_picture() {
        start_com();
        let (width, height) = (1920, 1080);
        let mut source: Vec<u8> = (0..width * height).flat_map(|i| [(i % 251) as u8, (i / 1920 % 241) as u8, (i % 97) as u8, 255]).collect();
        let (mut picture, mut encoder) = (vec![0; width * height * 3 / 2], Encoder::new(width, height).unwrap());
        let (mut convert, mut encode, mut bytes) = (Duration::ZERO, Duration::ZERO, 0);
        for _ in 0..90 {
            // Вся картинка сдвигается на строку, как при прокрутке страницы.
            source.rotate_left(width * 4 * 3);
            let started = Instant::now();
            nv12(&source, width * 4, 1, width, height, &mut picture);
            convert += started.elapsed();
            let started = Instant::now();
            bytes += encoder.encode(&picture).unwrap().len();
            encode += started.elapsed();
        }
        println!("кадр: цвета {:?}, кодек {:?}, {} КБ", convert / 90, encode / 90, bytes / 90 / 1024);
    }

    #[test]
    fn phone_messages_are_understood() {
        let parse = |text: &str| serde_json::from_str::<Message>(text).ok();
        assert_eq!(parse(r#"{"type":"move","x":0.5,"y":1}"#), Some(Message::Move { x: 0.5, y: 1.0 }));
        assert_eq!(parse(r#"{"type":"button","button":"right","down":true}"#), Some(Message::Button { button: Button::Right, down: true }));
        assert_eq!(parse(r#"{"type":"doubleClick"}"#), Some(Message::DoubleClick));
        assert_eq!(parse(r#"{"type":"keys","keys":["ctrl","c"]}"#), Some(Message::Keys { keys: vec!["ctrl".into(), "c".into()] }));
        assert_eq!(parse(r#"{"type":"text","text":"да"}"#), Some(Message::Text { erase: 0, text: "да".into() }));
        assert_eq!(parse(r#"{"type":"monitor","id":"x"}"#), Some(Message::Monitor { id: "x".into() }));
        assert_eq!(parse(r#"{"type":"shown"}"#), Some(Message::Shown));
        assert_eq!(parse(r#"{"type":"run","command":"cmd"}"#), None);
    }

    /// Связь пропала, пока держали кнопку: компьютер не должен остаться с зажатой мышью.
    #[tokio::test]
    async fn live_silent_phone_lets_go_of_the_mouse() {
        let core = Arc::new(Core::open(crate::settings::tests::legacy()).unwrap());
        let device = core.store.get().devices[0].id.clone();
        let (mut phone, computer) = tokio::io::duplex(1 << 20);
        let talking = async {
            let press = br#"{"type":"button","button":"left","down":true}"#;
            phone.write_u32(press.len() as u32).await.unwrap();
            phone.write_all(press).await.unwrap();
            sleep(Duration::from_secs(1)).await;
            assert_eq!(input::tests::sent(), ["+L"]);
            std::future::pending::<()>().await;
        };
        let started = Instant::now();
        tokio::select! {
            () = session(core, device, computer) => {}
            () = talking => {}
        }
        assert!(started.elapsed() < SILENCE + Duration::from_secs(3));
        assert_eq!(input::tests::sent(), ["-L"]);
    }

    #[test]
    fn live_monitors_are_listed() {
        let monitors = monitors();
        assert_eq!(monitors.iter().filter(|m| m.primary).count(), 1);
        assert!(monitors.iter().all(|m| m.id.starts_with(r"\\.\DISPLAY") && m.area.right > m.area.left));
        // Сообщение начинается со своей длины и вида.
        let state = state(&monitors, Some((&monitors[0].id, 1920, 1080)), None);
        assert_eq!(u32::from_be_bytes(state[..4].try_into().unwrap()) as usize, state.len() - 4);
        let json: serde_json::Value = serde_json::from_slice(&state[5..]).unwrap();
        assert_eq!((state[4], json["monitor"].as_str(), json["width"].as_u64()), (STATE, Some(monitors[0].id.as_str()), Some(1920)));
        assert_eq!(json["monitors"][0]["name"], "Монитор 1");
        assert!(json["monitors"][0].get("handle").is_none());
    }
}
