/*
 * context_stub.h — the minimal AbilityRuntime::Context D2 hands to
 * Window::Create.
 *
 * The local Window ignores the context.  This stub exists so the call has a
 * real object instead of nullptr, and so D3 has one place to grow.  It does
 * not fabricate resources, UI, tokens or filesystem paths: every accessor
 * that would need the real framework returns an empty value, and the reason
 * table in DESIGN §7.3.2 says so.  It is never used for anything else.
 */
#ifndef HAPSIM_CONTEXT_STUB_H
#define HAPSIM_CONTEXT_STUB_H

#include <memory>
#include <string>

#include "context.h"

namespace OHOS {
namespace AbilityRuntime {

class HapsimContext : public Context {
public:
    explicit HapsimContext(std::string bundleName);
    ~HapsimContext() override = default;

    std::string GetBundleName() const override;
    std::shared_ptr<Context> CreateBundleContext(const std::string &bundleName) override;
    std::shared_ptr<AppExecFwk::ApplicationInfo> GetApplicationInfo() const override;
    std::shared_ptr<Global::Resource::ResourceManager> GetResourceManager() const override;
    std::string GetBundleCodePath() const override;
    std::shared_ptr<AppExecFwk::HapModuleInfo> GetHapModuleInfo() const override;
    std::string GetBundleCodeDir() override;
    std::string GetCacheDir() override;
    std::string GetTempDir() override;
    std::string GetFilesDir() override;
    std::string GetResourceDir(const std::string &moduleName = "") override;
    bool IsUpdatingConfigurations() override;
    bool PrintDrawnCompleted() override;
    std::string GetDatabaseDir() override;
    int32_t GetSystemDatabaseDir(const std::string &groupId, bool checkExist,
        std::string &databaseDir) override;
    std::string GetPreferencesDir() override;
    int32_t GetSystemPreferencesDir(const std::string &groupId, bool checkExist,
        std::string &preferencesDir) override;
    std::string GetGroupDir(std::string groupId) override;
    std::string GetDistributedFilesDir() override;
    std::string GetCloudFileDir() override;
    std::string GetLogFileDir() override;
    sptr<IRemoteObject> GetToken() override;
    void SetToken(const sptr<IRemoteObject> &token) override;
    void SwitchArea(int mode) override;
    std::shared_ptr<Context> CreateModuleContext(const std::string &moduleName) override;
    std::shared_ptr<Context> CreateModuleContext(const std::string &bundleName,
        const std::string &moduleName) override;
    std::shared_ptr<Global::Resource::ResourceManager> CreateModuleResourceManager(
        const std::string &bundleName, const std::string &moduleName) override;
    int32_t CreateSystemHspModuleResourceManager(const std::string &bundleName,
        const std::string &moduleName,
        std::shared_ptr<Global::Resource::ResourceManager> &resourceManager) override;
    int GetArea() override;
    std::string GetProcessName() override;
    std::shared_ptr<AppExecFwk::Configuration> GetConfiguration() const override;
    std::string GetBaseDir() const override;
    Global::Resource::DeviceType GetDeviceType() const override;
    std::shared_ptr<Context> CreateAreaModeContext(int areaMode) override;
    std::shared_ptr<Context> CreateModuleOrPluginContext(const std::string &bundleName,
        const std::string &moduleName) override;
#ifdef SUPPORT_GRAPHICS
    std::shared_ptr<Context> CreateDisplayContext(uint64_t displayId) override;
#endif

private:
    std::string bundleName_;
};

} // namespace AbilityRuntime
} // namespace OHOS

#endif /* HAPSIM_CONTEXT_STUB_H */
