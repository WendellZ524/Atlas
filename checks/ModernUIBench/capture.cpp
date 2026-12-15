#include <windows.h>
#include <d3d11.h>
#include <windows.graphics.directx.direct3d11.interop.h>
#include <windows.graphics.capture.interop.h>
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Graphics.Capture.h>
#include <winrt/Windows.Graphics.DirectX.Direct3D11.h>

using namespace winrt;
using namespace winrt::Windows::Graphics::Capture;
using namespace winrt::Windows::Graphics::DirectX;
using namespace winrt::Windows::Graphics::DirectX::Direct3D11;

struct WindowCapture
{
    com_ptr<ID3D11Device> device;
    com_ptr<ID3D11DeviceContext> context;
    com_ptr<ID3D11Texture2D> staging;
    IDirect3DDevice gpu{nullptr};
    Direct3D11CaptureFramePool frames{nullptr};
    GraphicsCaptureSession session{nullptr};

    WindowCapture()
    {
        check_hresult(D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr,
                                        D3D11_CREATE_DEVICE_BGRA_SUPPORT, nullptr, 0, D3D11_SDK_VERSION,
                                        device.put(), nullptr, context.put()));
        auto dxgi = device.as<IDXGIDevice>();
        com_ptr<::IInspectable> winrt_device;
        check_hresult(CreateDirect3D11DeviceFromDXGIDevice(dxgi.get(), winrt_device.put()));
        gpu = winrt_device.as<IDirect3DDevice>();
    }

    void Start(HWND hwnd)
    {
        GraphicsCaptureItem item{nullptr};
        check_hresult(
            get_activation_factory<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()->CreateForWindow(
                hwnd, guid_of<GraphicsCaptureItem>(), put_abi(item)));
        frames = Direct3D11CaptureFramePool::CreateFreeThreaded(
            gpu, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, item.Size());
        session = frames.CreateCaptureSession(item);
        session.IsCursorCaptureEnabled(false);
        session.StartCapture();
    }

    HRESULT Read(UINT x, UINT y, UINT width, UINT height, BYTE *bgra)
    {
        auto frame = frames.TryGetNextFrame();
        if (!frame)
            return S_FALSE;
        auto source =
            frame.Surface().as<::Windows::Graphics::DirectX::Direct3D11::IDirect3DDxgiInterfaceAccess>();
        com_ptr<ID3D11Texture2D> tex;
        check_hresult(source->GetInterface(IID_PPV_ARGS(tex.put())));
        D3D11_TEXTURE2D_DESC desc{};
        tex->GetDesc(&desc);
        if (x + width > desc.Width || y + height > desc.Height)
            return E_INVALIDARG;
        if (!staging)
        {
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = desc.MiscFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
            desc.Width = width;
            desc.Height = height;
            check_hresult(device->CreateTexture2D(&desc, nullptr, staging.put()));
        }
        D3D11_BOX crop{x, y, 0, x + width, y + height, 1};
        context->CopySubresourceRegion(staging.get(), 0, 0, 0, 0, tex.get(), 0, &crop);
        D3D11_MAPPED_SUBRESOURCE mapped{};
        check_hresult(context->Map(staging.get(), 0, D3D11_MAP_READ, 0, &mapped));
        for (UINT i = 0; i < height; i++)
            memcpy(bgra + i * width * 4, static_cast<BYTE *>(mapped.pData) + i * mapped.RowPitch, width * 4);
        context->Unmap(staging.get(), 0);
        return S_OK;
    }

    ~WindowCapture()
    {
        if (session)
            session.Close();
        if (frames)
            frames.Close();
    }
};

extern "C" __declspec(dllexport) HRESULT OpenCapture(WindowCapture **out)
try
{
    *out = new WindowCapture();
    return S_OK;
}
catch (...)
{
    return to_hresult();
}
extern "C" __declspec(dllexport) HRESULT StartCapture(WindowCapture *p, HWND hwnd)
try
{
    p->Start(hwnd);
    return S_OK;
}
catch (...)
{
    return to_hresult();
}
extern "C" __declspec(dllexport) HRESULT ReadCapture(WindowCapture *p, UINT x, UINT y, UINT w, UINT h,
                                                     BYTE *out)
try
{
    return p->Read(x, y, w, h, out);
}
catch (...)
{
    return to_hresult();
}
extern "C" __declspec(dllexport) void CloseCapture(WindowCapture *p)
{
    delete p;
}
