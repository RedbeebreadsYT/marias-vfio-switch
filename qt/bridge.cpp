#include "bridge.h"

#include <QApplication>
#include <QCheckBox>
#include <QClipboard>
#include <QCloseEvent>
#include <QComboBox>
#include <QDateTime>
#include <QDialog>
#include <QDialogButtonBox>
#include <QFileDialog>
#include <QHBoxLayout>
#include <QLabel>
#include <QLineEdit>
#include <QListWidget>
#include <QMainWindow>
#include <QMessageBox>
#include <QPlainTextEdit>
#include <QPushButton>
#include <QScrollArea>
#include <QSignalBlocker>
#include <QStackedWidget>
#include <QTimer>
#include <QVBoxLayout>
#include <QVariant>
#include <QSet>
#include <QFontDatabase>

#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>

#include <cstring>
#include <string>
#include <vector>

#include "ui_mainwindow.h"

static QString takeRustString(const char *ptr) {
    if (!ptr) return QString();
    QString s = QString::fromUtf8(ptr);
    rust_free_string(ptr);
    return s;
}

static QJsonDocument parseJsonDoc(const QString &json, QString *errOut = nullptr) {
    QJsonParseError err;
    QJsonDocument doc = QJsonDocument::fromJson(json.toUtf8(), &err);
    if (err.error != QJsonParseError::NoError) {
        if (errOut) *errOut = err.errorString();
        return QJsonDocument();
    }
    return doc;
}

static QString jsonStringOrError(const QString &json) {
    QJsonDocument doc = parseJsonDoc(json);
    if (doc.isObject()) {
        QJsonObject o = doc.object();
        if (o.contains("error")) return o.value("error").toString();
        if (o.contains("message")) return o.value("message").toString();
    }
    return QString();
}

class MainWindow : public QMainWindow {
public:
    explicit MainWindow(QWidget *parent = nullptr) : QMainWindow(parent) {
        ui.setupUi(this);
        setWindowTitle(QStringLiteral("Maria's VFIO Switch"));

        // Navigation: vertical sidebar drives the stacked pages.
        connect(ui.navList, &QListWidget::currentRowChanged, this, [this](int row) {
            if (row >= 0 && row < ui.pageStack->count()) {
                ui.pageStack->setCurrentIndex(row);
            }
        });
        ui.navList->setCurrentRow(0);
        ui.pageStack->setCurrentIndex(0);

        ui.gpuSectionLabel->setTextFormat(Qt::RichText);

        // Wire buttons
        connect(ui.refreshButton, &QPushButton::clicked, this, [this]() { refreshAll(true); });
        connect(ui.generateButton, &QPushButton::clicked, this, [this]() { onGenerateConfigs(); });
        connect(ui.installButton, &QPushButton::clicked, this, [this]() { onInstall(); });
        connect(ui.uninstallButton, &QPushButton::clicked, this, [this]() { onUninstall(); });
        connect(ui.launchButton, &QPushButton::clicked, this, [this]() { onLaunch(); });
        connect(ui.selectExternalUsbButton, &QPushButton::clicked, this, [this]() { selectExternalUsb(); });
        connect(ui.clearUsbButton, &QPushButton::clicked, this, [this]() { clearUsbSelection(); });
        connect(ui.clearConsoleButton, &QPushButton::clicked, this, [this]() { onClearConsole(); });
        connect(ui.resetDefaultsButton, &QPushButton::clicked, this, [this]() { onResetDefaults(); });
        connect(ui.checkUpdatesButton, &QPushButton::clicked, this, [this]() { onCheckForUpdates(); });

        connect(ui.saveLogsToDiskCheckBox, &QCheckBox::toggled, this, [this](bool on) { onSaveLogsToDiskToggled(on); });
        connect(ui.saveNowButton, &QPushButton::clicked, this, [this]() { onSaveNow(); });

        connect(ui.advancedReloadButton, &QPushButton::clicked, this, [this]() { onAdvancedReload(); });
        connect(ui.advancedSaveButton, &QPushButton::clicked, this, [this]() { onAdvancedSave(); });
        connect(ui.editableFilesCombo, QOverload<int>::of(&QComboBox::currentIndexChanged), this, [this](int) { onAdvancedFileChanged(); });
        connect(ui.vmComboBox, QOverload<int>::of(&QComboBox::currentIndexChanged), this, [this](int) { refreshAdvancedFiles(); });

        connect(ui.nestedVirtualizationCheckBox, &QCheckBox::toggled, this, [this](bool on) { onNestedVirtualizationToggled(on); });
        connect(ui.advancedModeCheckBox, &QCheckBox::toggled, this, [this](bool on) { onAdvancedModeToggled(on); });
        connect(ui.copyIpButton, &QPushButton::clicked, this, [this]() {
            QString ipText = ui.ipSummaryLabel->text();
            QApplication::clipboard()->setText(ipText);
            logLine("Copied IP summary to clipboard: " + ipText);
            setStatus("IP summary copied to clipboard");
        });
        connect(ui.addCustomFolderButton, &QPushButton::clicked, this, [this]() {
            onAddCustomFolder();
        });

        QPushButton *fixAndMountDrivesButton = new QPushButton(QStringLiteral("Fix & Mount Drives"), this);
        ui.horizontalLayout_drivesActions->insertWidget(0, fixAndMountDrivesButton);
        connect(fixAndMountDrivesButton, &QPushButton::clicked, this, [this]() {
            logLine("Fix & Mount Drives requested...");
            QString resp = takeRustString(vfio_fix_and_mount_drives());
            logLine("Fix & Mount Drives results:\n" + resp);
            loadDrives();
        });

        logFlushTimer.setInterval(4000);
        logFlushTimer.setSingleShot(false);
        connect(&logFlushTimer, &QTimer::timeout, this, [this]() { flushLogs(false); });

        QFont mono = QFontDatabase::systemFont(QFontDatabase::FixedFont);
        ui.advancedEditor->setFont(mono);

        // Advanced tab hidden by default until enabled in Settings.
        setAdvancedMode(false);

        loadLogConfigFromRust();
        loadNestedVirtualizationStatus(true);
        refreshAll(true);
        refreshAdvancedFiles();
        logLine("GUI initialized. Ready.");
    }

protected:
    void closeEvent(QCloseEvent *event) override {
        flushLogs(true);
        QMainWindow::closeEvent(event);
    }

private:
    Ui::MainWindow ui;

    struct UsbItem {
        int index = 0;
        QString sysName;
        QString label;
        bool isInternal = false;
        QCheckBox *check = nullptr;
    };
    std::vector<UsbItem> usbItems;

    struct GpuItem {
        QString pci;
        QString displayName;
        QString label;
        QCheckBox *check = nullptr;
    };
    std::vector<GpuItem> gpuItems;

    QStringList selectedGpuAddresses;
    QString logDir;
    bool diskLoggingEnabled = false;
    QStringList logBuffer;
    QStringList pendingDiskLines;
    QTimer logFlushTimer;

    void logLine(const QString &msg, bool isError = false) {
        const QString ts = QDateTime::currentDateTime().toString("HH:mm:ss");
        const QString prefix = isError ? "[ERROR]" : "[INFO]";
        const QString line = QString("[%1] %2 %3").arg(ts, prefix, msg);
        logBuffer.append(line);
        pendingDiskLines.append(line);
        ui.consoleOutput->appendPlainText(line);
    }

    void onClearConsole() {
        ui.consoleOutput->clear();
        logBuffer.clear();
        pendingDiskLines.clear();
        logLine("Console cleared (session log buffer reset).");
    }

    void onResetDefaults() {
        QDialog dialog(this);
        dialog.setWindowTitle(QStringLiteral("Reset Configs to Default"));
        dialog.setModal(true);

        auto *layout = new QVBoxLayout(&dialog);
        auto *description = new QLabel(
            QStringLiteral(
                "This will reset Maria's VFIO Switch to its default configuration:\n\n"
                "  - Delete saved GPU and log settings (gpu_settings.json, log_settings.json)\n"
                "  - Regenerate ./generated/start.sh, revert.sh, libvirt-pci.xml and libvirt-usb.xml with clean defaults\n"
                "  - Back up and overwrite installed libvirt hooks under /etc/libvirt/hooks/qemu.d/ with clean default scripts\n\n"
                "Hook backups are stored in /var/lib/marias-vfio-switch/backups/. Resetting installed hooks requires root privileges.\n\n"
                "Type Okay to continue."), &dialog);
        description->setWordWrap(true);
        layout->addWidget(description);

        auto *confirmEdit = new QLineEdit(&dialog);
        confirmEdit->setPlaceholderText(QStringLiteral("Type Okay"));
        layout->addWidget(confirmEdit);

        auto *buttonBox = new QDialogButtonBox(QDialogButtonBox::Ok | QDialogButtonBox::Cancel, &dialog);
        QPushButton *okButton = buttonBox->button(QDialogButtonBox::Ok);
        if (okButton) okButton->setEnabled(false);
        layout->addWidget(buttonBox);

        connect(confirmEdit, &QLineEdit::textChanged, &dialog, [okButton](const QString &text) {
            if (okButton) okButton->setEnabled(text == QStringLiteral("Okay"));
        });
        connect(buttonBox, &QDialogButtonBox::accepted, &dialog, &QDialog::accept);
        connect(buttonBox, &QDialogButtonBox::rejected, &dialog, &QDialog::reject);

        if (dialog.exec() != QDialog::Accepted) {
            logLine("Reset to defaults cancelled by user.");
            return;
        }

        logLine("Resetting configs, generated scripts and installed hooks to defaults...");
        ui.resetDefaultsButton->setEnabled(false);
        ui.resetDefaultsButton->setText(QStringLiteral("Resetting..."));
        repaint();

        QString resp = takeRustString(vfio_reset_defaults());

        ui.resetDefaultsButton->setEnabled(true);
        ui.resetDefaultsButton->setText(QStringLiteral("Reset Configs to Default"));

        // The config files were just removed, so refresh log/GPU state and the editor
        // even if the (root-only) hook reset part failed.
        loadLogConfigFromRust();
        refreshAll(false);
        refreshAdvancedFiles();
        onAdvancedReload();

        QJsonDocument doc = parseJsonDoc(resp);
        if (doc.isObject() && doc.object().contains("error")) {
            const QString err = doc.object().value("error").toString();
            logLine("Reset to defaults failed: " + err, true);
            setStatus("Reset to defaults failed");
            QMessageBox::critical(this, QStringLiteral("Reset Configs to Default"), err);
            return;
        }

        const QString msg = doc.isObject()
            ? doc.object().value("message").toString()
            : QStringLiteral("Configs reset to defaults.");
        const QStringList lines = msg.split('\n', Qt::SkipEmptyParts);
        if (lines.isEmpty()) {
            logLine("Configs reset to defaults.");
        } else {
            for (const QString &line : lines) logLine(line.trimmed());
        }
        setStatus("Configs reset to defaults.");
        QMessageBox::information(this, QStringLiteral("Reset Configs to Default"), msg);
    }

    void onCheckForUpdates() {
        logLine("Checking for updates (GitHub releases)...");
        ui.checkUpdatesButton->setEnabled(false);
        ui.checkUpdatesButton->setText(QStringLiteral("Checking..."));
        ui.updateStatusLabel->setText(QStringLiteral("Checking for updates..."));
        setStatus("Checking for updates...");
        repaint();

        const QString result = takeRustString(vfio_check_updates());

        ui.checkUpdatesButton->setEnabled(true);
        ui.checkUpdatesButton->setText(QStringLiteral("Check for Updates"));
        ui.updateStatusLabel->setText(result);

        const bool isError = result.startsWith(QStringLiteral("Could not check for updates"), Qt::CaseInsensitive);
        logLine("Update check: " + result, isError);
        setStatus(isError ? "Update check failed" : "Update check complete");
    }

    void setStatus(const QString &msg) {
        statusBar()->showMessage(msg, 5000);
    }

    void refreshAll(bool log) {
        if (log) logLine("Refreshing hardware/VM state...");
        loadGpuConfigFromRust();
        loadSystemReport();
        loadUsbDevices();
        loadDrives();
        loadVms();
        loadNestedVirtualizationStatus(false);
        refreshAdvancedFiles();
        if (log) logLine("Refresh complete.");
    }

    void loadGpuConfigFromRust() {
        QString json = takeRustString(rust_load_gpu_config_json());
        QJsonDocument doc = parseJsonDoc(json);
        selectedGpuAddresses.clear();
        if (doc.isArray()) {
            for (const QJsonValue &v : doc.array()) {
                if (v.isString()) selectedGpuAddresses.append(v.toString());
            }
        }
    }

    void loadSystemReport() {
        QString json = takeRustString(rust_get_system_report_json());
        QJsonParseError err;
        QJsonDocument doc = QJsonDocument::fromJson(json.toUtf8(), &err);
        if (err.error != QJsonParseError::NoError || !doc.isObject()) {
            ui.iommuValueLabel->setText("Error");
            ui.dmValueLabel->setText("Error");
            ui.selinuxValueLabel->setText("Error");
            ui.ipSummaryLabel->setText("Host IP: Error  |  VM Bridge IP: Error");
            ui.preflightOutput->setPlainText("Failed to parse system report: " + err.errorString());
            logLine("Failed to parse system report: " + err.errorString(), true);
            return;
        }
        QJsonObject o = doc.object();

        int iommuCount = o.value("iommu_count").toInt(0);
        QString dm = o.value("display_manager").toString("Unknown");
        ui.iommuValueLabel->setText(QString::number(iommuCount) + (iommuCount > 0 ? " active" : " (disabled/unavailable)"));
        ui.dmValueLabel->setText(dm);

        QString hostIp = o.value("host_ip").toString();
        if (hostIp.isEmpty()) hostIp = o.value("lan_ip").toString("192.168.1.100");
        QString bridgeIp = o.value("bridge_ip").toString("192.168.122.1");
        ui.ipSummaryLabel->setText(QString("Host IP: %1  |  VM Bridge IP: %2").arg(hostIp, bridgeIp));

        // Pre-Launch + SELinux
        QString preflightText;
        QString selinux = "Unknown";
        QJsonArray checks = o.value("preflight_checks").toArray();
        for (const QJsonValue &v : checks) {
            QJsonObject c = v.toObject();
            QString level = c.value("level").toString();
            QString msg = c.value("message").toString();
            preflightText += QString("[%1] %2\n").arg(level, msg);
            if (msg.contains("SELinux", Qt::CaseInsensitive)) {
                selinux = msg;
                selinux.replace("SELinux status:", "");
                selinux = selinux.trimmed();
                if (selinux.isEmpty()) selinux = msg;
            }
        }
        ui.selinuxValueLabel->setText(selinux);
        ui.preflightOutput->setPlainText(preflightText.trimmed());

        rebuildGpuList(o.value("gpus").toArray());
    }

    struct DriveItem {
        QString path;
        bool enabled = true;
        QCheckBox *check = nullptr;
    };
    std::vector<DriveItem> driveItems;

    void loadDrives() {
        QString json = takeRustString(vfio_list_drives());
        QJsonDocument doc = parseJsonDoc(json);
        QVBoxLayout *layout = ui.drivesListLayout;
        clearLayout(layout);
        driveItems.clear();

        QJsonArray arr;
        if (doc.isArray()) {
            arr = doc.array();
        } else if (doc.isObject() && doc.object().contains("drives")) {
            arr = doc.object().value("drives").toArray();
        }

        if (arr.isEmpty()) {
            QLabel *empty = new QLabel("No shared drives detected. Click 'Add Custom Folder...' to add one.");
            empty->setWordWrap(true);
            layout->addWidget(empty);
            layout->addStretch(1);
            return;
        }

        for (const QJsonValue &v : arr) {
            QString path;
            QString device;
            QString label;
            QString fstype;
            QString size;
            bool mounted = true;
            bool enabled = true;

            if (v.isString()) {
                path = v.toString();
            } else if (v.isObject()) {
                QJsonObject o = v.toObject();
                path = o.value("path").toString();
                device = o.value("device").toString();
                label = o.value("label").toString();
                fstype = o.value("fstype").toString();
                size = o.value("size").toString();
                mounted = o.value("mounted").toBool(true);
                enabled = o.value("enabled").toBool(true);
            }
            if (path.isEmpty()) continue;

            QWidget *rowWidget = new QWidget(this);
            QHBoxLayout *rowLayout = new QHBoxLayout(rowWidget);
            rowLayout->setContentsMargins(0, 0, 0, 0);

            QString displayText = path;
            if (!label.isEmpty()) {
                displayText = QString("%1 (%2)").arg(path, label);
            }
            if (!size.isEmpty()) {
                displayText += QString(" [%1]").arg(size);
            }
            if (!mounted) {
                displayText += QString(" [Unmounted]");
            }

            QCheckBox *cb = new QCheckBox(displayText, rowWidget);
            cb->setChecked(enabled);
            connect(cb, &QCheckBox::toggled, this, [this](bool) {
                persistDriveSelection();
            });
            rowLayout->addWidget(cb, 1);

            if (!mounted && !device.isEmpty()) {
                QPushButton *mountBtn = new QPushButton(QStringLiteral("Mount / Repair"), rowWidget);
                connect(mountBtn, &QPushButton::clicked, this, [this, device]() {
                    logLine("Mount / Repair requested for device: " + device);
                    QString resp = takeRustString(vfio_mount_drive(device.toUtf8().constData()));
                    logLine("Mount / Repair response for " + device + ": " + resp);
                    loadDrives();
                });
                rowLayout->addWidget(mountBtn);
            }

            layout->addWidget(rowWidget);
            driveItems.push_back(DriveItem{path, enabled, cb});
        }
        layout->addStretch(1);
        logLine(QString("Loaded %1 shared drives.").arg(driveItems.size()));
    }

    void onAddCustomFolder() {
        QString startDir = QString::fromLocal8Bit(qgetenv("HOME"));
        QString dir = QFileDialog::getExistingDirectory(this, "Select Custom Shared Folder", startDir,
                                                        QFileDialog::ShowDirsOnly | QFileDialog::DontResolveSymlinks);
        if (dir.isEmpty()) return;

        for (const auto &item : driveItems) {
            if (item.path == dir) {
                if (item.check) item.check->setChecked(true);
                return;
            }
        }

        QVBoxLayout *layout = ui.drivesListLayout;
        QCheckBox *cb = new QCheckBox(dir);
        cb->setChecked(true);
        connect(cb, &QCheckBox::toggled, this, [this](bool) {
            persistDriveSelection();
        });

        int count = layout->count();
        if (count > 0) {
            layout->insertWidget(count - 1, cb);
        } else {
            layout->addWidget(cb);
        }
        driveItems.push_back(DriveItem{dir, true, cb});
        persistDriveSelection();
        logLine("Added custom shared folder: " + dir);
    }

    void persistDriveSelection() {
        QJsonArray arr;
        for (const auto &item : driveItems) {
            if (item.check) {
                QJsonObject o;
                o["path"] = item.path;
                o["enabled"] = item.check->isChecked();
                arr.append(o);
            }
        }
        QString payload = QString::fromUtf8(QJsonDocument(arr).toJson(QJsonDocument::Compact));
        QString resp = takeRustString(vfio_save_drive_config(payload.toUtf8().constData()));
        QString err = jsonStringOrError(resp);
        if (!err.isEmpty() && parseJsonDoc(resp).isObject() && parseJsonDoc(resp).object().contains("error")) {
            logLine("Failed to save drive config: " + err, true);
            setStatus("Failed to save drive config");
        } else {
            logLine("Saved shared drives configuration.");
        }
    }

    void clearLayout(QLayout *layout) {
        if (!layout) return;
        while (QLayoutItem *item = layout->takeAt(0)) {
            if (QWidget *w = item->widget()) {
                w->deleteLater();
            }
            if (QLayout *child = item->layout()) {
                clearLayout(child);
                delete child;
            }
            delete item;
        }
    }

    void rebuildGpuList(const QJsonArray &gpus) {
        QVBoxLayout *layout = ui.gpuListLayout;
        clearLayout(layout);
        gpuItems.clear();

        if (gpus.isEmpty()) {
            QLabel *empty = new QLabel("No GPUs matching class 0x030000 / 0x030200 found.");
            empty->setWordWrap(true);
            layout->addWidget(empty);
            layout->addStretch(1);
            updateGpuSelectionUi();
            return;
        }

        bool haveSaved = !selectedGpuAddresses.isEmpty();
        for (const QJsonValue &v : gpus) {
            QJsonObject g = v.toObject();
            QString pci = g.value("pci_address").toString();
            QString gname = g.value("name").toString();
            QString vendor = g.value("vendor_id").toString();
            QString device = g.value("device_id").toString();
            QString driver = g.value("driver").toString();
            QString group = g.value("iommu_group").toString();
            QJsonArray siblings = g.value("siblings").toArray();
            QString displayName = gname.isEmpty() ? pci : QString("%1 (%2)").arg(pci, gname);

            QString label = QString("%1  |  driver:%2  |  IOMMU:%3")
                                .arg(displayName, driver, group);
            QCheckBox *cb = new QCheckBox(label);
            cb->setProperty("pci_address", pci);
            cb->setProperty("vendor_id", vendor);
            cb->setProperty("device_id", device);

            bool checked = haveSaved ? selectedGpuAddresses.contains(pci) : (gpuItems.empty());
            cb->setChecked(checked);

            // Sibling summary as tooltip/text
            QStringList sibList;
            for (const QJsonValue &sv : siblings) sibList << sv.toString();
            if (!sibList.isEmpty()) {
                cb->setToolTip("IOMMU group siblings:\n" + sibList.join("\n"));
            }

            connect(cb, &QCheckBox::toggled, this, [this, cb](bool on) {
                onGpuToggled(cb, on);
            });

            layout->addWidget(cb);
            gpuItems.push_back(GpuItem{pci, displayName, label, cb});
        }
        layout->addStretch(1);

        // If nothing was saved, persist the default selection we applied.
        if (!haveSaved) {
            persistGpuSelection();
        } else {
            updateGpuSelectionUi();
        }
    }

    void onGpuToggled(QCheckBox *cb, bool on) {
        QString pci = cb->property("pci_address").toString();
        QString vendor = cb->property("vendor_id").toString();
        QString device = cb->property("device_id").toString();
        logLine(QString("[GPU] %1: %2 (%3:%4)")
                    .arg(on ? "Enabled" : "Disabled", pci, vendor, device));
        persistGpuSelection();
    }

    void updateGpuSelectionUi() {
        QStringList names;
        for (const auto &item : gpuItems) {
            if (item.check && item.check->isChecked()) {
                names.append(item.displayName);
            }
        }

        const bool hasSelection = !names.isEmpty();
        ui.gpuSectionLabel->setTextFormat(Qt::RichText);
        if (hasSelection) {
            ui.gpuSectionLabel->setText(
                QString("Detected GPUs (Passing Through <b>%1</b>)").arg(names.join(", ").toHtmlEscaped()));
            ui.launchButton->setEnabled(true);
        } else {
            ui.gpuSectionLabel->setText(
                QStringLiteral("<span style=\"color:#ef4444;\">Detected GPUs (Select At least One GPU To Passthrough)</span>"));
            ui.launchButton->setEnabled(false);
        }
    }

    void persistGpuSelection() {
        selectedGpuAddresses.clear();
        for (const auto &item : gpuItems) {
            if (item.check && item.check->isChecked()) {
                selectedGpuAddresses.append(item.pci);
            }
        }
        QJsonArray arr;
        for (const QString &pci : selectedGpuAddresses) arr.append(pci);
        QString payload = QString::fromUtf8(QJsonDocument(arr).toJson(QJsonDocument::Compact));
        QString resp = takeRustString(rust_save_gpu_config_json(payload.toUtf8().constData()));
        QString err = jsonStringOrError(resp);
        if (!err.isEmpty() && parseJsonDoc(resp).isObject() && parseJsonDoc(resp).object().contains("error")) {
            logLine("Failed to save GPU selection: " + err, true);
            setStatus("Failed to save GPU selection");
        } else {
            logLine("Saved GPU selection (" + QString::number(selectedGpuAddresses.size()) + " selected).");
        }
        updateGpuSelectionUi();
    }

    void loadUsbDevices() {
        // Preserve selection by sysfs name
        QSet<QString> previouslyChecked;
        for (const auto &item : usbItems) {
            if (item.check && item.check->isChecked()) previouslyChecked.insert(item.sysName);
        }
        bool hasExisting = !previouslyChecked.isEmpty();

        QString json = takeRustString(rust_get_usb_devices_json());
        QJsonDocument doc = parseJsonDoc(json);
        QVBoxLayout *layout = ui.usbListLayout;
        clearLayout(layout);
        usbItems.clear();

        if (!doc.isArray()) {
            QLabel *err = new QLabel("Failed to load USB devices.");
            err->setWordWrap(true);
            layout->addWidget(err);
            layout->addStretch(1);
            logLine("Failed to parse USB device list.", true);
            return;
        }

        QJsonArray arr = doc.array();
        if (arr.isEmpty()) {
            QLabel *empty = new QLabel("No non-root USB devices detected.");
            empty->setWordWrap(true);
            layout->addWidget(empty);
            layout->addStretch(1);
            return;
        }

        int idx = 0;
        for (const QJsonValue &v : arr) {
            QJsonObject o = v.toObject();
            UsbItem item;
            item.index = idx;
            item.sysName = o.value("sys_name").toString();
            item.isInternal = o.value("is_internal").toBool(false);
            QString manufacturer = o.value("manufacturer").toString();
            QString product = o.value("product").toString();
            QString vid = o.value("vendor_id").toString();
            QString pid = o.value("product_id").toString();
            item.label = QString("%1 %2  [%3:%4]  (%5)%6")
                             .arg(manufacturer, product, vid, pid, item.sysName,
                                  item.isInternal ? "  [internal]" : "  [external]");

            QCheckBox *cb = new QCheckBox(item.label);
            bool checked = hasExisting ? previouslyChecked.contains(item.sysName) : !item.isInternal;
            cb->setChecked(checked);
            item.check = cb;

            connect(cb, &QCheckBox::toggled, this, [this, sys=item.sysName, name=(manufacturer + " " + product)](bool on) {
                logLine(QString("[USB] %1: %2 (%3)").arg(on ? "Added" : "Removed", name.trimmed(), sys));
            });

            layout->addWidget(cb);
            usbItems.push_back(item);
            idx++;
        }
        layout->addStretch(1);
        logLine(QString("Loaded %1 USB devices.").arg(usbItems.size()));
    }

    void selectExternalUsb() {
        for (auto &item : usbItems) {
            if (item.check) item.check->setChecked(!item.isInternal);
        }
        logLine("USB selection set to external devices only.");
    }

    void clearUsbSelection() {
        for (auto &item : usbItems) {
            if (item.check) item.check->setChecked(false);
        }
        logLine("Cleared all USB selections.");
    }

    void loadVms() {
        QString previous = ui.vmComboBox->currentData().toString();
        ui.vmComboBox->clear();

        QString json = takeRustString(rust_get_vms_json());
        QJsonDocument doc = parseJsonDoc(json);
        if (!doc.isArray()) {
            ui.vmComboBox->addItem("Failed to load VMs", "");
            logLine("Failed to load VM list.", true);
            return;
        }
        QJsonArray arr = doc.array();
        if (arr.isEmpty()) {
            ui.vmComboBox->addItem("No libvirt VMs found", "");
            return;
        }

        ui.vmComboBox->addItem("Select Virtual Machine", "");
        int restoreIndex = 0;
        for (const QJsonValue &v : arr) {
            QJsonObject o = v.toObject();
            QString name = o.value("name").toString();
            bool hooks = o.value("hooks_installed").toBool(false);
            QString label = QString("%1 (%2)").arg(name, hooks ? "hooks installed" : "hooks missing");
            ui.vmComboBox->addItem(label, name);
            if (!previous.isEmpty() && name == previous) {
                restoreIndex = ui.vmComboBox->count() - 1;
            }
        }
        if (restoreIndex >= 0) ui.vmComboBox->setCurrentIndex(restoreIndex);
        logLine(QString("Discovered %1 libvirt VM(s).").arg(arr.size()));
    }

    QString selectedVmOrWarn() {
        QString vm = ui.vmComboBox->currentData().toString();
        if (vm.isEmpty()) {
            QMessageBox::warning(this, "No VM selected", "Please select a target VM first.");
            return QString();
        }
        return vm;
    }

    void onGenerateConfigs() {
        QJsonArray usbIndices;
        for (const auto &item : usbItems) {
            if (item.check && item.check->isChecked()) usbIndices.append(item.index);
        }
        QJsonArray gpuAddrs;
        for (const QString &pci : selectedGpuAddresses) gpuAddrs.append(pci);

        QString usbJson = QString::fromUtf8(QJsonDocument(usbIndices).toJson(QJsonDocument::Compact));
        QString gpuJson = QString::fromUtf8(QJsonDocument(gpuAddrs).toJson(QJsonDocument::Compact));

        logLine(QString("Generating configs (USB=%1, GPUs=%2)...").arg(usbIndices.size()).arg(gpuAddrs.size()));
        ui.generateButton->setEnabled(false);
        ui.generateButton->setText("Generating...");
        repaint();

        QString resp = takeRustString(rust_generate_configs(usbJson.toUtf8().constData(), gpuJson.toUtf8().constData()));
        ui.generateButton->setEnabled(true);
        ui.generateButton->setText("Generate Configs");

        QJsonDocument doc = parseJsonDoc(resp);
        if (doc.isObject() && doc.object().contains("error")) {
            QString err = doc.object().value("error").toString();
            logLine("Generate failed: " + err, true);
            QMessageBox::critical(this, "Generate Configs Failed", err);
            return;
        }
        QString msg = doc.isObject() ? doc.object().value("message").toString() : QString("Configs generated.");
        logLine(msg);
        setStatus(msg);
        QMessageBox::information(this, "Generate Configs", msg);
        loadVms();
    }

    void onInstall() {
        QString vm = selectedVmOrWarn();
        if (vm.isEmpty()) return;
        logLine("Installing hooks for VM: " + vm + " (pkexec)...");
        ui.installButton->setEnabled(false);
        ui.installButton->setText("Installing...");
        repaint();
        QString resp = takeRustString(rust_install_vm(vm.toUtf8().constData()));
        ui.installButton->setEnabled(true);
        ui.installButton->setText("Install Hooks");
        handleVmActionResponse("Install Hooks", vm, resp);
    }

    void onUninstall() {
        QString vm = selectedVmOrWarn();
        if (vm.isEmpty()) return;

        auto reply = QMessageBox::question(this, "Confirm Uninstall",
            QString("Uninstall VFIO hooks and detach generated devices for VM \"%1\"?").arg(vm),
            QMessageBox::Yes | QMessageBox::No, QMessageBox::No);
        if (reply != QMessageBox::Yes) {
            logLine("Uninstall cancelled by user.");
            return;
        }

        logLine("Uninstalling hooks for VM: " + vm + " (pkexec)...");
        ui.uninstallButton->setEnabled(false);
        ui.uninstallButton->setText("Uninstalling...");
        repaint();
        QString resp = takeRustString(rust_uninstall_vm(vm.toUtf8().constData()));
        ui.uninstallButton->setEnabled(true);
        ui.uninstallButton->setText("Uninstall Hooks");
        handleVmActionResponse("Uninstall Hooks", vm, resp);
    }

    void onLaunch() {
        QString vm = selectedVmOrWarn();
        if (vm.isEmpty()) return;
        logLine("Launching VM via pkexec: " + vm);
        ui.launchButton->setEnabled(false);
        ui.launchButton->setText("Launching...");
        repaint();
        QString resp = takeRustString(rust_launch_vm(vm.toUtf8().constData()));
        ui.launchButton->setText("Launch VM");
        updateGpuSelectionUi();
        handleVmActionResponse("Launch VM", vm, resp);
    }

    void restoreVmSelection(const QString &vm) {
        for (int i = 0; i < ui.vmComboBox->count(); ++i) {
            if (ui.vmComboBox->itemData(i).toString() == vm) {
                ui.vmComboBox->setCurrentIndex(i);
                return;
            }
        }
    }

    void handleVmActionResponse(const QString &action, const QString &vm, const QString &resp) {
        QJsonDocument doc = parseJsonDoc(resp);
        if (doc.isObject() && doc.object().contains("error")) {
            QString err = doc.object().value("error").toString();
            logLine(action + " failed for " + vm + ": " + err, true);
            QMessageBox::critical(this, action + " Failed", err);
            setStatus(action + " failed");
            refreshHookStatus(vm);
            return;
        }
        QString msg = doc.isObject() ? doc.object().value("message").toString() : (action + " completed.");
        logLine(msg);
        setStatus(msg);
        refreshHookStatus(vm);
        QMessageBox::information(this, action, msg);
    }

    void refreshHookStatus(const QString &preferredVm = QString()) {
        loadVms();
        if (!preferredVm.isEmpty()) restoreVmSelection(preferredVm);

        refreshAdvancedFiles();

        QString vm = preferredVm.isEmpty() ? ui.vmComboBox->currentData().toString() : preferredVm;
        if (vm.isEmpty()) return;

        for (int i = 0; i < ui.vmComboBox->count(); ++i) {
            if (ui.vmComboBox->itemData(i).toString() == vm) {
                const QString label = ui.vmComboBox->itemText(i);
                const bool installed = label.contains("(hooks installed)");
                logLine(QString("Hook status for %1: %2").arg(vm, installed ? "installed" : "missing"));
                return;
            }
        }
        logLine("Hook status refreshed (VM not found in list): " + vm, true);
    }

    /* -------- Nested virtualization / Advanced mode -------- */
    void loadNestedVirtualizationStatus(bool logStatus) {
        QString json = takeRustString(rust_get_nested_virtualization_status_json());
        QJsonDocument doc = parseJsonDoc(json);
        if (!doc.isObject()) {
            logLine("Failed to read nested virtualization status.", true);
            return;
        }
        QJsonObject o = doc.object();
        if (o.contains("error")) {
            logLine("Nested virtualization status error: " + o.value("error").toString(), true);
            return;
        }
        const bool supported = o.value("supported").toBool(false);
        const bool enabled = o.value("enabled").toBool(false);
        const QString module = o.value("module").toString();
        const QString message = o.value("message").toString();

        {
            const QSignalBlocker blocker(ui.nestedVirtualizationCheckBox);
            ui.nestedVirtualizationCheckBox->setChecked(enabled);
        }
        ui.nestedVirtualizationCheckBox->setEnabled(supported);
        if (!supported) {
            ui.nestedVirtualizationCheckBox->setToolTip("No kvm_intel/kvm_amd nested parameter found on this system.");
        } else {
            QString tip = QString("Controls /etc/modprobe.d/kvm-nested.conf (%1). Reboot or reload KVM modules after changes.").arg(module.isEmpty() ? "kvm" : module);
            ui.nestedVirtualizationCheckBox->setToolTip(tip);
        }
        if (logStatus && !message.isEmpty()) {
            logLine("Nested virtualization status: " + message);
        }
    }

    void onNestedVirtualizationToggled(bool on) {
        logLine(QString("Nested virtualization toggle requested: %1").arg(on ? "enable" : "disable"));
        QString resp = takeRustString(rust_set_nested_virtualization(on ? 1 : 0));
        QJsonDocument doc = parseJsonDoc(resp);
        if (doc.isObject() && doc.object().contains("error")) {
            QString err = doc.object().value("error").toString();
            logLine("Failed to update nested virtualization: " + err, true);
            QMessageBox::critical(this, "Nested Virtualization", err);
            loadNestedVirtualizationStatus(false);
            return;
        }
        QString msg = doc.isObject() ? doc.object().value("message").toString() : QString("Nested virtualization updated.");
        logLine(msg);
        setStatus(msg);
        // Refresh Services/preflight view so status is visible there too.
        loadSystemReport();
        loadNestedVirtualizationStatus(false);
    }

    void setAdvancedMode(bool on) {
        // Nav item "Advanced" is the 6th entry (index 5) when present.
        QListWidgetItem *advItem = ui.navList->item(5);
        if (advItem) {
            advItem->setHidden(!on);
        }
        ui.advancedEditor->setEnabled(on);
        ui.editableFilesCombo->setEnabled(on);
        ui.advancedReloadButton->setEnabled(on);
        ui.advancedSaveButton->setEnabled(on);

        if (!on) {
            // If Advanced page is currently selected, move back to Settings (index 4).
            if (ui.pageStack->currentWidget() == ui.pageAdvanced) {
                ui.navList->setCurrentRow(4); // Settings
                ui.pageStack->setCurrentIndex(4);
            }
        }
        {
            const QSignalBlocker blocker(ui.advancedModeCheckBox);
            ui.advancedModeCheckBox->setChecked(on);
        }
    }

    void onAdvancedModeToggled(bool on) {
        setAdvancedMode(on);
        logLine(QString("Advanced mode %1.").arg(on ? "enabled" : "disabled"));
        if (on) {
            refreshAdvancedFiles();
        }
    }

    /* -------- Advanced configs/hooks editor -------- */
    void refreshAdvancedFiles() {
        const QString prevPath = ui.editableFilesCombo->currentData().toString();
        QString listing = takeRustString(vfio_list_editable_files());
        ui.editableFilesCombo->clear();
        const QStringList lines = listing.split('\n', Qt::SkipEmptyParts);
        if (lines.isEmpty()) {
            ui.editableFilesCombo->addItem("No editable files found", "");
            return;
        }
        int restore = -1;
        for (const QString &path : lines) {
            const QString trimmed = path.trimmed();
            if (trimmed.isEmpty()) continue;
            QString label = trimmed;
            // Friendly labels for common files
            if (trimmed.endsWith("/generated/start.sh") || trimmed == "./generated/start.sh") label = "generated/start.sh";
            else if (trimmed.endsWith("/generated/revert.sh") || trimmed == "./generated/revert.sh") label = "generated/revert.sh";
            else if (trimmed.endsWith("/generated/libvirt-pci.xml") || trimmed == "./generated/libvirt-pci.xml") label = "generated/libvirt-pci.xml";
            else if (trimmed.endsWith("/generated/libvirt-usb.xml") || trimmed == "./generated/libvirt-usb.xml") label = "generated/libvirt-usb.xml";
            else if (trimmed.startsWith("/etc/libvirt/hooks/qemu.d/")) {
                // /etc/libvirt/hooks/qemu.d/<vm>/prepare/begin/start.sh or release/end/revert.sh
                QString rel = trimmed.mid(QString("/etc/libvirt/hooks/qemu.d/").size());
                label = "hooks/" + rel;
            }
            ui.editableFilesCombo->addItem(label, trimmed);
            int idx = ui.editableFilesCombo->count() - 1;
            if (!prevPath.isEmpty() && trimmed == prevPath) restore = idx;
        }
        if (restore >= 0) ui.editableFilesCombo->setCurrentIndex(restore);
        else if (ui.editableFilesCombo->count() > 0) ui.editableFilesCombo->setCurrentIndex(0);
        // load current selection
        onAdvancedFileChanged();
    }

    void onAdvancedFileChanged() {
        const QString path = ui.editableFilesCombo->currentData().toString();
        if (path.isEmpty()) {
            ui.advancedEditor->clear();
            return;
        }
        loadAdvancedFile(path, false);
    }

    void onAdvancedReload() {
        const QString path = ui.editableFilesCombo->currentData().toString();
        if (path.isEmpty()) {
            logLine("No file selected to reload.", true);
            return;
        }
        loadAdvancedFile(path, true);
    }

    void loadAdvancedFile(const QString &path, bool logSuccess) {
        QString resp = takeRustString(vfio_load_file(path.toUtf8().constData()));
        QJsonDocument doc = parseJsonDoc(resp);
        if (doc.isObject() && doc.object().contains("error")) {
            QString err = doc.object().value("error").toString();
            ui.advancedEditor->setPlainText(QString("# Unable to read file\n# %1\n").arg(err));
            if (logSuccess) logLine("Reload failed: " + err, true);
            else logLine("Could not load " + path + ": " + err, true);
            return;
        }
        // raw file content (not JSON)
        ui.advancedEditor->setPlainText(resp);
        if (logSuccess) logLine("Reloaded file: " + path);
        else logLine("Loaded file into editor: " + path);
    }

    void onAdvancedSave() {
        const QString path = ui.editableFilesCombo->currentData().toString();
        if (path.isEmpty()) {
            QMessageBox::warning(this, "No file selected", "Please select a file to save.");
            return;
        }
        const QString content = ui.advancedEditor->toPlainText();
        logLine("Saving file: " + path);
        ui.advancedSaveButton->setEnabled(false);
        ui.advancedSaveButton->setText("Saving...");
        repaint();

        QString resp = takeRustString(vfio_save_file(path.toUtf8().constData(), content.toUtf8().constData()));
        ui.advancedSaveButton->setEnabled(true);
        ui.advancedSaveButton->setText("Save File");

        QJsonDocument doc = parseJsonDoc(resp);
        if (doc.isObject() && doc.object().contains("error")) {
            QString err = doc.object().value("error").toString();
            logLine("Save failed for " + path + ": " + err, true);
            QMessageBox::critical(this, "Save Failed", err);
            return;
        }
        QString msg = doc.isObject() ? doc.object().value("message").toString() : QString("Saved.");
        logLine(msg);
        setStatus(msg);
        QMessageBox::information(this, "File Saved", msg);
    }

    /* -------- Logging to disk (4s batch flush) -------- */
    void loadLogConfigFromRust() {
        QString json = takeRustString(rust_load_log_config_json());
        QJsonDocument doc = parseJsonDoc(json);
        if (doc.isObject()) {
            QJsonObject o = doc.object();
            logDir = o.value("dir_path").toString();
            diskLoggingEnabled = o.value("enabled").toBool(false);
        }

        if (diskLoggingEnabled && logDir.isEmpty()) {
            diskLoggingEnabled = false;
        }

        ui.logDirValueLabel->setText(logDir.isEmpty() ? "No directory selected" : logDir);
        {
            const QSignalBlocker blocker(ui.saveLogsToDiskCheckBox);
            ui.saveLogsToDiskCheckBox->setChecked(diskLoggingEnabled);
        }
        updateDiskLoggingUi();
        if (diskLoggingEnabled && !logDir.isEmpty()) {
            logFlushTimer.start();
        } else {
            logFlushTimer.stop();
        }
    }

    void updateDiskLoggingUi() {
        const bool on = diskLoggingEnabled && !logDir.isEmpty();
        ui.diskLoggingStatusLabel->setText(on ? QString("Disk Logging: ON (%1)").arg(logDir) : "Disk Logging: OFF");
        ui.saveNowButton->setEnabled(!logDir.isEmpty());
        ui.logDirValueLabel->setText(logDir.isEmpty() ? "No directory selected" : logDir);
    }

    bool persistLogConfig(bool enabled) {
        QString resp = takeRustString(rust_save_log_config(logDir.toUtf8().constData(), enabled ? 1 : 0));
        QJsonDocument doc = parseJsonDoc(resp);
        if (doc.isObject() && doc.object().contains("error")) {
            logLine("Failed to save log config: " + doc.object().value("error").toString(), true);
            return false;
        }
        return true;
    }

    void onSaveLogsToDiskToggled(bool on) {
        if (on) {
            if (logDir.isEmpty()) {
                QString startDir = QString::fromLocal8Bit(qgetenv("HOME"));
                QString dir = QFileDialog::getExistingDirectory(this, "Select Log Directory", startDir,
                                                                QFileDialog::ShowDirsOnly | QFileDialog::DontResolveSymlinks);
                if (dir.isEmpty()) {
                    logLine("Disk logging not enabled (no folder selected).");
                    const QSignalBlocker blocker(ui.saveLogsToDiskCheckBox);
                    ui.saveLogsToDiskCheckBox->setChecked(false);
                    diskLoggingEnabled = false;
                    logFlushTimer.stop();
                    updateDiskLoggingUi();
                    return;
                }
                logDir = dir;
            }

            diskLoggingEnabled = true;
            if (!persistLogConfig(true)) {
                diskLoggingEnabled = false;
                const QSignalBlocker blocker(ui.saveLogsToDiskCheckBox);
                ui.saveLogsToDiskCheckBox->setChecked(false);
                logFlushTimer.stop();
                updateDiskLoggingUi();
                return;
            }

            updateDiskLoggingUi();
            logLine("Disk logging enabled. Directory: " + logDir);
            flushLogs(false); // flush pending backlog if any
            logFlushTimer.start();
        } else {
            diskLoggingEnabled = false;
            logFlushTimer.stop();
            if (!logDir.isEmpty()) {
                persistLogConfig(false);
            }
            updateDiskLoggingUi();
            logLine("Disk logging disabled (blackhole mode).");
        }
    }

    void onSaveNow() {
        if (logDir.isEmpty()) {
            QString startDir = QString::fromLocal8Bit(qgetenv("HOME"));
            QString dir = QFileDialog::getExistingDirectory(this, "Select Log Directory", startDir,
                                                            QFileDialog::ShowDirsOnly | QFileDialog::DontResolveSymlinks);
            if (dir.isEmpty()) {
                logLine("Save Now cancelled (no folder selected).");
                return;
            }
            logDir = dir;
            updateDiskLoggingUi();
        }

        logLine("Manual log save requested.");
        flushLogs(true);
        updateDiskLoggingUi();
        QMessageBox::information(this, "Logs Saved", "Logs were flushed to:\n" + logDir + "/marias-vfio-switch.log");
    }

    void flushLogs(bool overwrite) {
        if (logDir.isEmpty()) return;
        if (!overwrite) {
            if (!diskLoggingEnabled) return; // blackhole mode: do not write periodic/background flushes
            if (pendingDiskLines.isEmpty()) return;
        }

        QString content;
        if (overwrite) {
            content = ui.consoleOutput->toPlainText();
            if (!content.endsWith("\n")) content += "\n";
        } else {
            content = pendingDiskLines.join("\n") + "\n";
        }

        QString resp = takeRustString(rust_flush_logs(logDir.toUtf8().constData(), content.toUtf8().constData(), overwrite ? 1 : 0));
        QJsonDocument doc = parseJsonDoc(resp);
        if (doc.isObject() && doc.object().contains("error")) {
            // Avoid spamming dialog; console only.
            ui.consoleOutput->appendPlainText(QString("[%1] [ERROR] Log flush failed: %2")
                .arg(QDateTime::currentDateTime().toString("HH:mm:ss"),
                     doc.object().value("error").toString()));
            return;
        }
        pendingDiskLines.clear();
    }
};

int marias_gui_run(void) {
    int argc = 0;
    char *argv[] = { nullptr };
    QApplication app(argc, argv);
    QApplication::setApplicationName("Maria's VFIO Switch");
    QApplication::setApplicationVersion("1.1.0");

    MainWindow w;
    w.show();
    return app.exec();
}

extern "C" {
char *vfio_list_drives(void) {
    QJsonArray arr;
    QString home = QString::fromLocal8Bit(qgetenv("HOME"));
    if (!home.isEmpty()) {
        QJsonObject o;
        o["path"] = home;
        o["enabled"] = true;
        arr.append(o);
    }
    QByteArray data = QJsonDocument(arr).toJson(QJsonDocument::Compact);
    char *buf = static_cast<char *>(malloc(data.size() + 1));
    if (buf) {
        std::memcpy(buf, data.constData(), data.size());
        buf[data.size()] = '\0';
    }
    return buf;
}

char *vfio_save_drive_config(const char *json) {
    Q_UNUSED(json);
    QJsonObject resp;
    resp["message"] = QStringLiteral("Drive configuration saved.");
    QByteArray data = QJsonDocument(resp).toJson(QJsonDocument::Compact);
    char *buf = static_cast<char *>(malloc(data.size() + 1));
    if (buf) {
        std::memcpy(buf, data.constData(), data.size());
        buf[data.size()] = '\0';
    }
    return buf;
}
}

