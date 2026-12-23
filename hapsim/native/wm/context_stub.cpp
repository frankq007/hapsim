/* context_stub.cpp — see context_stub.h for the contract. */
#include "context_stub.h"

#include <utility>

namespace OHOS {
namespace AbilityRuntime {

/* IsContext() (inline in the header) ODR-uses this static.  Define it here;
 * the local object never crosses into an image Context. */
const size_t Context::CONTEXT_TYPE_ID = 0;

HapsimContext::HapsimContext(std::string bundleName)
    : bundleName_(std::move(bundleName))
{
}

std::string HapsimContext::GetBundleName() const
{
    return bundleName_;
}

std::shared_ptr<Context> HapsimContext::CreateBundleContext(const std::string &bundleName)
{
    (void)bundleName;
    return nullptr;
}

std::shared_ptr<AppExecFwk::ApplicationInfo> HapsimContext::GetApplicationInfo() const
{
    return nullptr;
}

std::shared_ptr<Global::Resource::ResourceManager> HapsimContext::GetResourceManager() const
{
    return nullptr;
}

std::string HapsimContext::GetBundleCodePath() const
{
    return {};
}

std::shared_ptr<AppExecFwk::HapModuleInfo> HapsimContext::GetHapModuleInfo() const
{
    return nullptr;
}

std::string HapsimContext::GetBundleCodeDir()
{
    return {};
}

std::string HapsimContext::GetCacheDir()
{
    return {};
}

std::string HapsimContext::GetTempDir()
{
    return {};
}

std::string HapsimContext::GetFilesDir()
{
    return {};
}

std::string HapsimContext::GetResourceDir(const std::string &moduleName)
{
    (void)moduleName;
    return {};
}

bool HapsimContext::IsUpdatingConfigurations()
{
    return false;
}

bool HapsimContext::PrintDrawnCompleted()
{
    return false;
}

std::string HapsimContext::GetDatabaseDir()
{
    return {};
}

int32_t HapsimContext::GetSystemDatabaseDir(const std::string &groupId, bool checkExist,
    std::string &databaseDir)
{
    (void)groupId;
    (void)checkExist;
    databaseDir.clear();
    return -1;
}

std::string HapsimContext::GetPreferencesDir()
{
    return {};
}

int32_t HapsimContext::GetSystemPreferencesDir(const std::string &groupId,
    bool checkExist, std::string &preferencesDir)
{
    (void)groupId;
    (void)checkExist;
    preferencesDir.clear();
    return -1;
}

std::string HapsimContext::GetGroupDir(std::string groupId)
{
    (void)groupId;
    return {};
}

std::string HapsimContext::GetDistributedFilesDir()
{
    return {};
}

std::string HapsimContext::GetCloudFileDir()
{
    return {};
}

std::string HapsimContext::GetLogFileDir()
{
    return {};
}

sptr<IRemoteObject> HapsimContext::GetToken()
{
    return sptr<IRemoteObject>();
}

void HapsimContext::SetToken(const sptr<IRemoteObject> &token)
{
    (void)token;
}

void HapsimContext::SwitchArea(int mode)
{
    (void)mode;
}

std::shared_ptr<Context> HapsimContext::CreateModuleContext(const std::string &moduleName)
{
    (void)moduleName;
    return nullptr;
}

std::shared_ptr<Context> HapsimContext::CreateModuleContext(const std::string &bundleName,
    const std::string &moduleName)
{
    (void)bundleName;
    (void)moduleName;
    return nullptr;
}

std::shared_ptr<Global::Resource::ResourceManager> HapsimContext::CreateModuleResourceManager(
    const std::string &bundleName, const std::string &moduleName)
{
    (void)bundleName;
    (void)moduleName;
    return nullptr;
}

int32_t HapsimContext::CreateSystemHspModuleResourceManager(const std::string &bundleName,
    const std::string &moduleName,
    std::shared_ptr<Global::Resource::ResourceManager> &resourceManager)
{
    (void)bundleName;
    (void)moduleName;
    resourceManager.reset();
    return -1;
}

int HapsimContext::GetArea()
{
    return 0;
}

std::string HapsimContext::GetProcessName()
{
    return "hapsim";
}

std::shared_ptr<AppExecFwk::Configuration> HapsimContext::GetConfiguration() const
{
    return nullptr;
}

std::string HapsimContext::GetBaseDir() const
{
    return {};
}

Global::Resource::DeviceType HapsimContext::GetDeviceType() const
{
    return static_cast<Global::Resource::DeviceType>(0);
}

std::shared_ptr<Context> HapsimContext::CreateAreaModeContext(int areaMode)
{
    (void)areaMode;
    return nullptr;
}

std::shared_ptr<Context> HapsimContext::CreateModuleOrPluginContext(
    const std::string &bundleName, const std::string &moduleName)
{
    (void)bundleName;
    (void)moduleName;
    return nullptr;
}

#ifdef SUPPORT_GRAPHICS
std::shared_ptr<Context> HapsimContext::CreateDisplayContext(uint64_t displayId)
{
    (void)displayId;
    return nullptr;
}
#endif

} // namespace AbilityRuntime
} // namespace OHOS
