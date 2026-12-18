const { invoke } = window.__TAURI__.core;

let diskLoggingActive = false;
let currentLogDir = '';
let logFlushIntervalId = null;
let selectedGpuAddresses = [];
let allLogs = [];
let pendingDiskLogs = [];

// Logger helper
function logMessage(text, isError = false) {
    const timestamp = new Date().toISOString().substring(11, 19);
    const prefix = isError ? '[ERROR]' : '[INFO]';
    const line = `[${timestamp}] ${prefix} ${text}`;

    allLogs.push(line);
    pendingDiskLogs.push(line);

    const output = document.getElementById('console-output');
    const badge = document.getElementById('pill-disk-log-status');

    if (output) {
        output.textContent = allLogs.join('\n');
        output.scrollTop = output.scrollHeight;
        const drawer = output.closest('.console-drawer');
        if (drawer) drawer.scrollTop = drawer.scrollHeight;
    }

    if (badge) {
        badge.textContent = diskLoggingActive ? 'Disk Logging: ON' : 'Disk Logging: OFF';
        badge.className = `badge ${diskLoggingActive ? 'pass' : 'warn'}`;
    }
}

function showToast(message, isError = false) {
    const toast = document.getElementById('status-toast');
    toast.textContent = message;
    toast.className = `toast ${isError ? 'error' : ''}`;
    logMessage(message, isError);
    setTimeout(() => {
        toast.className = 'toast hidden';
    }, 5000);
}

// Custom Modal Promise Wrapper
function showModal(title, message, isWarning = false) {
    return new Promise((resolve) => {
        const modal = document.getElementById('custom-modal');
        const modalTitle = document.getElementById('modal-title');
        const modalMessage = document.getElementById('modal-message');
        const confirmBtn = document.getElementById('modal-confirm-btn');
        const cancelBtn = document.getElementById('modal-cancel-btn');

        modalTitle.textContent = title;
        modalMessage.textContent = message;
        confirmBtn.className = `btn ${isWarning ? 'warning' : 'primary'}`;
        confirmBtn.textContent = isWarning ? 'Proceed' : 'Confirm';

        modal.classList.remove('hidden');

        function cleanup() {
            modal.classList.add('hidden');
            confirmBtn.removeEventListener('click', onConfirm);
            cancelBtn.removeEventListener('click', onCancel);
        }

        function onConfirm() {
            cleanup();
            resolve(true);
        }

        function onCancel() {
            cleanup();
            resolve(false);
        }

        confirmBtn.addEventListener('click', onConfirm);
        cancelBtn.addEventListener('click', onCancel);
    });
}

let flushInFlight = false;

// Flush logs to disk backend helper
async function flushLogsNow(overwrite = false) {
    if (!currentLogDir) return;
    if (flushInFlight) return;
    const snapshot = overwrite ? allLogs.join('\n') : pendingDiskLogs.join('\n');
    if (!snapshot && !overwrite) return;

    flushInFlight = true;
    try {
        await invoke('flush_logs_to_disk', {
            dirPath: currentLogDir,
            content: overwrite ? snapshot : snapshot + '\n',
            overwrite
        });
        // After a full overwrite save, the current session buffer is fully persisted.
        // After an incremental append, clear only the flushed pending lines.
        pendingDiskLogs = [];
    } catch (error) {
        console.error('Failed to flush logs to disk:', error);
        throw error;
    } finally {
        flushInFlight = false;
    }
}

function updateSettingsUi() {
    const settingsToggle = document.getElementById('toggle-disk-logs');
    const pathDiv = document.getElementById('settings-log-dir');
    const diskPill = document.getElementById('pill-disk-log-status');
    const saveNowBtn = document.getElementById('btn-save-logs-now');
    const pickDirBtn = document.getElementById('btn-pick-log-dir');

    if (settingsToggle) settingsToggle.checked = diskLoggingActive;
    if (pathDiv) {
        pathDiv.textContent = currentLogDir || 'No directory selected';
        pathDiv.title = currentLogDir || 'No directory selected';
    }
    if (diskPill) {
        diskPill.textContent = diskLoggingActive ? 'Disk Logging: ON' : 'Disk Logging: OFF';
        diskPill.className = `badge ${diskLoggingActive ? 'pass' : 'warn'}`;
    }
    // Keep actions available regardless of toggle state: users can pick a dir or save manually.
    if (saveNowBtn) saveNowBtn.disabled = false;
    if (pickDirBtn) pickDirBtn.disabled = false;
}

async function loadUsbDevices() {
    const usbContainer = document.getElementById('usb-container');
    
    // Capture currently checked USB Sys names before refresh
    const previouslyChecked = new Set();
    document.querySelectorAll('#usb-container input[type="checkbox"]').forEach(cb => {
        if (cb.checked) {
            previouslyChecked.add(cb.getAttribute('data-sys'));
        }
    });
    const hasExistingChecks = previouslyChecked.size > 0;

    try {
        const devices = await invoke('get_usb_devices');
        if (!devices || devices.length === 0) {
            usbContainer.innerHTML = '<p class="placeholder">No non-root USB devices detected.</p>';
            return;
        }

        usbContainer.innerHTML = devices.map((dev, idx) => {
            let isChecked = false;
            if (hasExistingChecks) {
                isChecked = previouslyChecked.has(dev.sys_name);
            } else {
                isChecked = !dev.is_internal; // default: check external only
            }

            const internalBadge = dev.is_internal
                ? '<span class="internal-badge">Internal</span>'
                : '<span class="internal-badge" style="background: rgba(39,174,96,0.15); color: #27ae60; border-color: rgba(39,174,96,0.3);">External</span>';
            return `
                <div class="usb-item" data-sys="${dev.sys_name}">
                    <div class="usb-details">
                        <span class="usb-name">${dev.manufacturer} ${dev.product} ${internalBadge}</span>
                        <span class="usb-meta">Sys: ${dev.sys_name} | ID: ${dev.vendor_id}:${dev.product_id}</span>
                    </div>
                    <label class="breeze-switch" title="Toggle USB passthrough">
                        <input type="checkbox" id="usb-${idx}" value="${idx}" data-sys="${dev.sys_name}" data-name="${dev.manufacturer} ${dev.product}" ${isChecked ? 'checked' : ''}>
                        <span class="breeze-slider"></span>
                    </label>
                </div>
            `;
        }).join('');

        // Attach real-time USB toggle logging listeners
        document.querySelectorAll('#usb-container input[type="checkbox"]').forEach(cb => {
            cb.addEventListener('change', () => {
                const name = cb.getAttribute('data-name');
                const sys = cb.getAttribute('data-sys');
                if (cb.checked) {
                    logMessage(`[USB] Added: ${name} (${sys})`);
                } else {
                    logMessage(`[USB] Removed: ${name} (${sys})`);
                }
            });
        });

        logMessage(`Loaded ${devices.length} USB devices.`);
    } catch (error) {
        console.error('Failed to load USB devices:', error);
        usbContainer.innerHTML = `<p class="placeholder" style="color: #da4453;">Failed to scan USB devices: ${error.message || error}</p>`;
        logMessage(`Failed to scan USB devices: ${error.message || error}`, true);
    }
}

async function loadVms() {
    const vmSelect = document.getElementById('vm-select');
    const currentVal = vmSelect.value;
    try {
        const vms = await invoke('get_vms');
        if (!vms || vms.length === 0) {
            vmSelect.innerHTML = '<option value="">No libvirt VMs found</option>';
            return;
        }

        vmSelect.innerHTML = '<option value="">Select Virtual Machine</option>' + vms.map(vm => {
            const hookStatus = vm.hooks_installed ? '✓ Hooks Installed' : '✗ Hooks Missing';
            return `<option value="${vm.name}">${vm.name} (${hookStatus})</option>`;
        }).join('');

        if (currentVal) {
            vmSelect.value = currentVal;
        }
        logMessage(`Discovered ${vms.length} libvirt virtual machines.`);
    } catch (error) {
        console.error('Failed to load VMs:', error);
        vmSelect.innerHTML = '<option value="">Failed to load VMs</option>';
        logMessage(`Failed to load VMs: ${error.message || error}`, true);
    }
}

async function generateConfigs() {
    const checkboxes = document.querySelectorAll('#usb-container input[type="checkbox"]:checked');
    const selectedUsbIndices = Array.from(checkboxes).map(cb => parseInt(cb.value, 10));

    const generateBtn = document.getElementById('generate-btn');
    generateBtn.disabled = true;
    generateBtn.textContent = 'Generating Configs...';
    logMessage('Generating VFIO configurations...');

    try {
        const resultMessage = await invoke('generate_configs', {
            selectedUsbIndices,
            selectedGpuAddresses
        });
        showToast(`Success: ${resultMessage}`);
        logMessage(resultMessage);
        await loadVms();
    } catch (error) {
        console.error('Failed to generate VFIO configs:', error);
        showToast(`Error generating configs: ${error.message || error}`, true);
        logMessage(`Error generating configs: ${error.message || error}`, true);
    } finally {
        generateBtn.disabled = false;
        generateBtn.textContent = 'Generate Configs';
    }
}

async function installVm() {
    const vmSelect = document.getElementById('vm-select');
    const vmName = vmSelect.value;
    if (!vmName) {
        showToast('Please select a target VM first.', true);
        return;
    }

    const installBtn = document.getElementById('install-btn');
    installBtn.disabled = true;
    installBtn.textContent = 'Installing...';
    logMessage(`Installing hooks for VM: ${vmName}`);

    try {
        const resultMessage = await invoke('install_for_vm', { vmName });
        showToast(`Success: ${resultMessage}`);
        logMessage(resultMessage);
        await loadVms();
        vmSelect.value = vmName;
    } catch (error) {
        console.error('Failed to install hooks:', error);
        showToast(`Error installing hooks: ${error.message || error}`, true);
        logMessage(`Error installing hooks: ${error.message || error}`, true);
    } finally {
        installBtn.disabled = false;
        installBtn.textContent = 'Install Hooks';
    }
}

async function uninstallVm() {
    const vmSelect = document.getElementById('vm-select');
    const vmName = vmSelect.value;
    if (!vmName) {
        showToast('Please select a target VM first.', true);
        return;
    }

    const confirmed = await showModal(
        'Confirm Uninstall Hooks',
        `Are you sure you want to uninstall VFIO hooks and restore VM "${vmName}" to virtual graphics?`,
        true
    );
    if (!confirmed) {
        logMessage('Uninstallation cancelled by user.');
        return;
    }

    const uninstallBtn = document.getElementById('uninstall-btn');
    uninstallBtn.disabled = true;
    uninstallBtn.textContent = 'Uninstalling...';
    logMessage(`Uninstalling hooks for VM: ${vmName}`);

    try {
        const resultMessage = await invoke('uninstall_for_vm', { vmName });
        showToast(`Success: ${resultMessage}`);
        logMessage(resultMessage);
        await loadVms();
        vmSelect.value = vmName;
    } catch (error) {
        console.error('Failed to uninstall hooks:', error);
        showToast(`Error uninstalling hooks: ${error.message || error}`, true);
        logMessage(`Error uninstalling hooks: ${error.message || error}`, true);
    } finally {
        uninstallBtn.disabled = false;
        uninstallBtn.textContent = 'Uninstall Hooks';
    }
}

async function launchVm() {
    const vmSelect = document.getElementById('vm-select');
    const vmName = vmSelect.value;
    if (!vmName) {
        showToast('Please select a target VM first.', true);
        return;
    }

    const confirmed = await showModal(
        'Confirm VM Launch',
        `Launching "${vmName}" will switch the desktop display manager off and hand the GPU to the VM. Proceed?`,
        true
    );
    if (!confirmed) {
        logMessage('VM launch cancelled by user.');
        return;
    }

    const launchBtn = document.getElementById('launch-btn');
    launchBtn.disabled = true;
    launchBtn.textContent = 'Launching...';
    logMessage(`Launching VM: ${vmName}`);

    try {
        const resultMessage = await invoke('launch_vm', { vmName });
        showToast(`Success: ${resultMessage}`);
        logMessage(resultMessage);
    } catch (error) {
        console.error('Failed to launch VM:', error);
        showToast(`Error launching VM: ${error.message || error}`, true);
        logMessage(`Error launching VM: ${error.message || error}`, true);
    } finally {
        launchBtn.disabled = false;
        launchBtn.textContent = 'Launch VM';
    }
}

async function loadSystemReport() {
    const refreshBtn = document.getElementById('refresh-btn');
    refreshBtn.disabled = true;
    refreshBtn.textContent = 'Scanning...';
    logMessage('Running system inspection and preflight checks...');

    try {
        const gpuConfig = await invoke('load_gpu_config');
        selectedGpuAddresses = Array.isArray(gpuConfig) ? gpuConfig : (gpuConfig.selected_pci_addresses || []);
        const report = await invoke('get_system_report');

        // Update Summary
        const iommuEl = document.getElementById('iommu-count');
        iommuEl.textContent = report.iommu_count > 0 ? `${report.iommu_count} active` : '0 (Disabled or unavailable)';
        iommuEl.className = `value ${report.iommu_count > 0 ? '' : 'loading'}`;

        const dmEl = document.getElementById('display-manager');
        dmEl.textContent = report.display_manager;

        // Update Top Status Pills
        const pillIommu = document.getElementById('status-iommu');
        const pillIommuContainer = document.getElementById('pill-iommu');
        pillIommu.textContent = report.iommu_count > 0 ? `${report.iommu_count} Groups` : 'Disabled';
        pillIommuContainer.className = `pill ${report.iommu_count > 0 ? 'pass' : 'fail'}`;

        const pillDm = document.getElementById('status-dm');
        const pillDmContainer = document.getElementById('pill-dm');
        pillDm.textContent = report.display_manager;
        pillDmContainer.className = report.display_manager.toLowerCase().includes('none') ? 'pill warn' : 'pill pass';

        // Check SELinux from preflight checks
        let selinuxStatus = 'Unknown';
        let selinuxLevel = 'warn';
        if (report.preflight_checks) {
            for (const item of report.preflight_checks) {
                if (item.message.includes('SELinux')) {
                    selinuxStatus = item.message.replace('SELinux status: ', '');
                    selinuxLevel = item.level.toLowerCase();
                }
            }
        }
        const pillSelinux = document.getElementById('status-selinux');
        const pillSelinuxContainer = document.getElementById('pill-selinux');
        pillSelinux.textContent = selinuxStatus;
        pillSelinuxContainer.className = `pill ${selinuxLevel}`;

        // Update GPUs
        const gpusContainer = document.getElementById('gpus-container');
        if (!report.gpus || report.gpus.length === 0) {
            gpusContainer.innerHTML = '<p class="placeholder">No GPUs matching class 0x030000 / 0x030200 found.</p>';
        } else {
            gpusContainer.innerHTML = report.gpus.map((gpu, idx) => `
                <div class="gpu-item">
                    <div class="gpu-header">
                        <span>GPU #${idx + 1}: ${gpu.pci_address}</span>
                        <span>Group ${gpu.iommu_group}</span>
                    </div>
                    <div class="gpu-details">
                        <div>Vendor ID: ${gpu.vendor_id}</div>
                        <div>Device ID: ${gpu.device_id}</div>
                        <div>Class: ${gpu.class}</div>
                        <div>Driver: ${gpu.driver}</div>
                    </div>
                    <div class="gpu-toggle-row">
                        <span>Pass Through GPU</span>
                        <label class="breeze-switch" title="Toggle GPU passthrough">
                            <input type="checkbox" id="gpu-${idx}" data-pci-address="${gpu.pci_address}" data-vendor="${gpu.vendor_id}" data-device="${gpu.device_id}" ${selectedGpuAddresses.includes(gpu.pci_address) ? 'checked' : ''}>
                            <span class="breeze-slider"></span>
                        </label>
                    </div>
                    <div class="siblings-list">
                        <strong>IOMMU Group Sibling Devices:</strong>
                        ${gpu.siblings.length === 0 ? '<span> (none)</span>' : `<ul>${gpu.siblings.map(s => `<li>${s}</li>`).join('')}</ul>`}
                    </div>
                </div>
            `).join('');

            document.querySelectorAll('#gpus-container input[type="checkbox"]').forEach(cb => {
                cb.addEventListener('change', async () => {
                    const pciAddress = cb.getAttribute('data-pci-address');
                    const vendor = cb.getAttribute('data-vendor');
                    const device = cb.getAttribute('data-device');
                    selectedGpuAddresses = Array.from(
                        document.querySelectorAll('#gpus-container input[type="checkbox"]:checked')
                    ).map(toggle => toggle.getAttribute('data-pci-address'));

                    const action = cb.checked ? 'Enabled' : 'Disabled';
                    logMessage(`[GPU] ${action} passthrough: ${pciAddress} (${vendor}:${device})`);
                    try {
                        await invoke('save_gpu_config', {
                            selectedPciAddresses: selectedGpuAddresses
                        });
                    } catch (error) {
                        console.error('Failed to save GPU selection:', error);
                        showToast(`Failed to save GPU selection: ${error.message || error}`, true);
                    }
                });
            });
        }

        // Update Pre-flight Audits
        const preflightContainer = document.getElementById('preflight-container');
        if (!report.preflight_checks || report.preflight_checks.length === 0) {
            preflightContainer.innerHTML = '<p class="placeholder">No pre-flight checks recorded.</p>';
        } else {
            preflightContainer.innerHTML = report.preflight_checks.map(item => {
                const badgeClass = item.level.toLowerCase();
                return `
                    <div class="preflight-item">
                        <span class="badge ${badgeClass}">${item.level}</span>
                        <span>${item.message}</span>
                    </div>
                `;
            }).join('');
        }
        logMessage('System inspection completed.');

    } catch (error) {
        console.error('Failed to get system report:', error);
        document.getElementById('iommu-count').textContent = 'Error';
        document.getElementById('display-manager').textContent = 'Error';
        document.getElementById('gpus-container').innerHTML = `<p class="placeholder" style="color: #da4453;">Failed to load system report: ${error.message || error}</p>`;
        document.getElementById('preflight-container').innerHTML = `<p class="placeholder" style="color: #da4453;">Error running pre-flight checks: ${error.message || error}</p>`;
        showToast('Failed to load system report: ' + (error.message || error), true);
        logMessage(`Failed to load system report: ${error.message || error}`, true);
    } finally {
        refreshBtn.disabled = false;
        refreshBtn.textContent = 'Refresh Hardware Scan';
    }
}

window.addEventListener('DOMContentLoaded', async () => {
    // Ensure the console drawer title stays readable and consistent.
    const logsTitleArea = document.querySelector('.logs-title-area');
    if (logsTitleArea) {
        logsTitleArea.style.minWidth = '0';
        logsTitleArea.style.overflow = 'hidden';
        const titleSpan = logsTitleArea.querySelector('span:nth-child(2)');
        if (titleSpan) {
            titleSpan.textContent = 'Console';
            titleSpan.style.whiteSpace = 'nowrap';
            titleSpan.style.overflow = 'hidden';
            titleSpan.style.textOverflow = 'ellipsis';
            titleSpan.style.flexShrink = '1';
            titleSpan.style.minWidth = '0';
        }
    }

    // Tab Navigation
    document.querySelectorAll('.nav-item').forEach(btn => {
        btn.addEventListener('click', () => {
            const tabName = btn.getAttribute('data-tab');
            document.querySelectorAll('.nav-item').forEach(b => b.classList.remove('active'));
            document.querySelectorAll('.tab-pane').forEach(p => p.classList.remove('active'));

            btn.classList.add('active');
            const pane = document.getElementById(`tab-${tabName}`);
            if (pane) pane.classList.add('active');
        });
    });

    const clearLogsBtn = document.getElementById('btn-clear-logs');
    if (clearLogsBtn) {
        clearLogsBtn.addEventListener('click', () => {
            const timestamp = new Date().toISOString().substring(11, 19);
            allLogs = [`[${timestamp}] Console buffer cleared.`];
            pendingDiskLogs = [];
            const output = document.getElementById('console-output');
            if (output) output.textContent = allLogs[0];
        });
    }

    // Load Persistent Log Configuration
    try {
        const logConfig = await invoke('load_log_config');
        diskLoggingActive = !!(logConfig && logConfig.enabled);
        currentLogDir = (logConfig && logConfig.dir_path) ? logConfig.dir_path : '';

        // If enabled but no directory is configured, fall back to safe memory-only mode.
        if (diskLoggingActive && !currentLogDir) {
            diskLoggingActive = false;
            logMessage('Disk logging was enabled but no directory is configured; reverted to memory-only mode.', true);
            try {
                await invoke('save_log_config', { enabled: false, dirPath: '' });
            } catch (saveErr) {
                console.error('Failed to persist corrected log config:', saveErr);
            }
        }

        updateSettingsUi();

        if (diskLoggingActive) {
            logMessage(`Disk logging active. Saving to: ${currentLogDir}/marias-vfio-switch.log`);
            if (logFlushIntervalId) clearInterval(logFlushIntervalId);
            logFlushIntervalId = setInterval(() => {
                flushLogsNow(false).catch(err => console.error('Scheduled log flush failed:', err));
            }, 4000);
            // Persist the startup log lines immediately so the file exists/is up to date.
            await flushLogsNow(true);
        } else {
            logMessage('Disk logging is disabled.');
        }
    } catch (e) {
        console.error('Failed to load log config:', e);
        logMessage(`Failed to load log config: ${e.message || e}`, true);
        updateSettingsUi();
    }

    // Settings Tab Disk Log Toggle Switch Handler (#toggle-disk-logs)
    const settingsDiskToggle = document.getElementById('toggle-disk-logs');
    if (settingsDiskToggle) {
        settingsDiskToggle.addEventListener('change', async () => {
            diskLoggingActive = settingsDiskToggle.checked;
            if (diskLoggingActive) {
                if (!currentLogDir) {
                    try {
                        const pickedDir = await invoke('pick_log_directory');
                        if (pickedDir) {
                            currentLogDir = pickedDir;
                        }
                    } catch (err) {
                        console.error('Failed to pick directory:', err);
                        showToast(`Failed to pick log directory: ${err.message || err}`, true);
                    }
                }
                if (!currentLogDir) {
                    diskLoggingActive = false;
                    settingsDiskToggle.checked = false;
                    showToast('Log directory selection cancelled. Disk logging remains off.', true);
                    updateSettingsUi();
                    return;
                }

                try {
                    await invoke('save_log_config', { enabled: true, dirPath: currentLogDir });
                } catch (err) {
                    diskLoggingActive = false;
                    settingsDiskToggle.checked = false;
                    updateSettingsUi();
                    showToast(`Failed to save log config: ${err.message || err}`, true);
                    logMessage(`Failed to enable disk logging: ${err.message || err}`, true);
                    return;
                }

                logMessage(`[DISK] Enabled. Flushing every 4s to ${currentLogDir}/marias-vfio-switch.log`);
                showToast('Disk logging enabled.');

                if (logFlushIntervalId) clearInterval(logFlushIntervalId);
                logFlushIntervalId = setInterval(() => {
                    flushLogsNow(false).catch(err => console.error('Scheduled log flush failed:', err));
                }, 4000);
                // Full snapshot so the file contains the whole session log so far.
                try {
                    await flushLogsNow(true);
                } catch (err) {
                    showToast(`Disk logging enabled but initial flush failed: ${err.message || err}`, true);
                    logMessage(`Initial log flush failed: ${err.message || err}`, true);
                }
            } else {
                // Flush any remaining buffered lines before turning disk logging off.
                if (currentLogDir && pendingDiskLogs.length > 0) {
                    try {
                        await flushLogsNow(false);
                    } catch (err) {
                        console.error('Failed to flush pending logs before disabling:', err);
                    }
                }
                if (logFlushIntervalId) {
                    clearInterval(logFlushIntervalId);
                    logFlushIntervalId = null;
                }
                try {
                    await invoke('save_log_config', { enabled: false, dirPath: currentLogDir });
                } catch (err) {
                    showToast(`Failed to save log config: ${err.message || err}`, true);
                    logMessage(`Failed to persist disk logging off state: ${err.message || err}`, true);
                }
                logMessage('[DISK] Disabled.');
                showToast('Disk logging disabled.');
            }
            updateSettingsUi();
        });
    }

    // Choose Folder button handler (#btn-pick-log-dir)
    const pickLogDirBtn = document.getElementById('btn-pick-log-dir');
    if (pickLogDirBtn) {
        pickLogDirBtn.addEventListener('click', async () => {
            try {
                const pickedDir = await invoke('pick_log_directory');
                if (pickedDir) {
                    currentLogDir = pickedDir;
                    updateSettingsUi();
                    await invoke('save_log_config', { enabled: diskLoggingActive, dirPath: currentLogDir });
                    showToast(`Log save directory updated to: ${currentLogDir}`);
                    logMessage(`[DISK] Log directory set to: ${currentLogDir}`);
                    // If logging is already active, persist a full snapshot to the new location.
                    if (diskLoggingActive) {
                        try {
                            await flushLogsNow(true);
                        } catch (flushErr) {
                            console.error('Failed to flush logs to new directory:', flushErr);
                            showToast(`Directory updated but initial flush failed: ${flushErr.message || flushErr}`, true);
                        }
                    }
                }
            } catch (err) {
                console.error('Failed to pick log directory:', err);
                showToast(`Failed to select directory: ${err.message || err}`, true);
                logMessage(`Failed to pick log directory: ${err.message || err}`, true);
            }
        });
    }

    // Save Logs Now manual button handler (#btn-save-logs-now)
    const saveLogsNowBtn = document.getElementById('btn-save-logs-now');
    if (saveLogsNowBtn) {
        saveLogsNowBtn.addEventListener('click', async () => {
            if (!currentLogDir) {
                try {
                    const pickedDir = await invoke('pick_log_directory');
                    if (pickedDir) {
                        currentLogDir = pickedDir;
                        await invoke('save_log_config', { enabled: diskLoggingActive, dirPath: currentLogDir });
                        updateSettingsUi();
                        logMessage(`[DISK] Log directory set to: ${currentLogDir}`);
                    }
                } catch (err) {
                    console.error('Failed to pick directory:', err);
                    showToast(`Failed to select directory: ${err.message || err}`, true);
                    logMessage(`Failed to select directory: ${err.message || err}`, true);
                }
            }
            if (!currentLogDir) {
                showToast('Log directory required to save.', true);
                return;
            }

            try {
                // Include the manual-save marker in the snapshot we write.
                logMessage(`[DISK] Manual save: writing full log to ${currentLogDir}/marias-vfio-switch.log`);
                await flushLogsNow(true);
                showToast(`Logs saved to ${currentLogDir}/marias-vfio-switch.log`);
            } catch (err) {
                showToast(`Failed to save logs: ${err.message || err}`, true);
                logMessage(`Failed to save logs manually: ${err.message || err}`, true);
            }
        });
    }

    // Reset Saved Preferences handler
    const resetPrefsBtn = document.getElementById('reset-prefs-btn');
    if (resetPrefsBtn) {
        resetPrefsBtn.addEventListener('click', async () => {
            const confirmed = await showModal(
                'Confirm Reset Saved Preferences',
                'Are you sure you want to reset all saved GPU and log preferences? This will clear settings files in ~/.config/marias-vfio-switch/.',
                true
            );
            if (!confirmed) return;

            try {
                await invoke('save_gpu_config', { selectedPciAddresses: [] });
                await invoke('save_log_config', { enabled: false, dirPath: '' });
                diskLoggingActive = false;
                currentLogDir = '';
                selectedGpuAddresses = [];
                if (logFlushIntervalId) {
                    clearInterval(logFlushIntervalId);
                    logFlushIntervalId = null;
                }
                updateSettingsUi();
                showToast('Saved preferences reset successfully.');
                logMessage('[CONFIG] Saved GPU and log preferences reset.');
                await loadSystemReport();
            } catch (error) {
                console.error('Failed to reset preferences:', error);
                showToast(`Failed to reset preferences: ${error.message || error}`, true);
                logMessage(`Failed to reset preferences: ${error.message || error}`, true);
            }
        });
    }

    // Beforeunload buffer flush (best-effort). Uses Tauri invoke; may not always complete
    // during abrupt shutdown, but preserves the normal close path.
    window.addEventListener('beforeunload', () => {
        if (diskLoggingActive && currentLogDir && pendingDiskLogs.length > 0) {
            try {
                const content = pendingDiskLogs.join('\n') + '\n';
                // Fire-and-forget: async work is not guaranteed on unload, but this is the
                // best effort available from the webview without a backend exit hook.
                invoke('flush_logs_to_disk', {
                    dirPath: currentLogDir,
                    content,
                    overwrite: false
                });
            } catch (e) {
                // Swallow unload-time errors to avoid interfering with shutdown.
            }
        }
    });

    // Quick USB buttons
    document.getElementById('select-external-btn').addEventListener('click', () => {
        document.querySelectorAll('#usb-container input[type="checkbox"]').forEach(cb => {
            const item = cb.closest('.usb-item');
            if (item && !item.textContent.includes('[Internal]')) {
                if (!cb.checked) {
                    cb.checked = true;
                    const name = cb.getAttribute('data-name');
                    const sys = cb.getAttribute('data-sys');
                    logMessage(`[USB] Added: ${name} (${sys})`);
                }
            }
        });
        logMessage('Selected all external USB devices.');
    });

    document.getElementById('clear-usb-btn').addEventListener('click', () => {
        document.querySelectorAll('#usb-container input[type="checkbox"]').forEach(cb => {
            if (cb.checked) {
                cb.checked = false;
                const name = cb.getAttribute('data-name');
                const sys = cb.getAttribute('data-sys');
                logMessage(`[USB] Removed: ${name} (${sys})`);
            }
        });
        logMessage('Cleared all USB device selections.');
    });

    document.getElementById('refresh-btn').addEventListener('click', () => {
        loadSystemReport();
        loadUsbDevices();
        loadVms();
    });

    document.getElementById('generate-btn').addEventListener('click', generateConfigs);
    document.getElementById('install-btn').addEventListener('click', installVm);
    document.getElementById('uninstall-btn').addEventListener('click', uninstallVm);
    document.getElementById('launch-btn').addEventListener('click', launchVm);

    // Initial load
    loadSystemReport();
    loadUsbDevices();
    loadVms();
});
