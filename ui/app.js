const { invoke } = window.__TAURI__.core;

function showToast(message, isError = false) {
    const toast = document.getElementById('status-toast');
    toast.textContent = message;
    toast.className = `toast ${isError ? 'error' : ''}`;
    setTimeout(() => {
        toast.className = 'toast hidden';
    }, 5000);
}

async function loadUsbDevices() {
    const usbContainer = document.getElementById('usb-container');
    try {
        const devices = await invoke('get_usb_devices');
        if (!devices || devices.length === 0) {
            usbContainer.innerHTML = '<p class="placeholder">No non-root USB devices detected.</p>';
            return;
        }

        usbContainer.innerHTML = devices.map((dev, idx) => {
            const isChecked = !dev.is_internal ? 'checked' : '';
            const internalBadge = dev.is_internal ? '<span class="internal-badge">[internal]</span>' : '';
            return `
                <div class="usb-item">
                    <input type="checkbox" id="usb-${idx}" value="${idx}" ${isChecked}>
                    <div class="usb-details">
                        <span class="usb-name">${dev.manufacturer} ${dev.product} ${internalBadge}</span>
                        <span class="usb-meta">Sys: ${dev.sys_name} | Vendor: ${dev.vendor_id} | Product: ${dev.product_id}</span>
                    </div>
                </div>
            `;
        }).join('');
    } catch (error) {
        console.error('Failed to load USB devices:', error);
        usbContainer.innerHTML = `<p class="placeholder" style="color: #f85149;">Failed to scan USB devices: ${error.message || error}</p>`;
    }
}

async function loadVms() {
    const vmSelect = document.getElementById('vm-select');
    try {
        const vms = await invoke('get_vms');
        if (!vms || vms.length === 0) {
            vmSelect.innerHTML = '<option value="">No libvirt VMs found</option>';
            return;
        }

        vmSelect.innerHTML = '<option value="">-- Select Target VM --</option>' + vms.map(vm => {
            const hookStatus = vm.hooks_installed ? '✓ Hooks Installed' : '✗ Hooks Missing';
            return `<option value="${vm.name}">${vm.name} (${hookStatus})</option>`;
        }).join('');
    } catch (error) {
        console.error('Failed to load VMs:', error);
        vmSelect.innerHTML = '<option value="">Failed to load VMs</option>';
    }
}

async function generateConfigs() {
    const checkboxes = document.querySelectorAll('#usb-container input[type="checkbox"]:checked');
    const selectedIndices = Array.from(checkboxes).map(cb => parseInt(cb.value, 10));

    const generateBtn = document.getElementById('generate-btn');
    generateBtn.disabled = true;
    generateBtn.textContent = 'Generating Configs...';

    try {
        const resultMessage = await invoke('generate_configs', { selectedIndices });
        showToast(`[+] Success: ${resultMessage}`);
        await loadVms();
    } catch (error) {
        console.error('Failed to generate VFIO configs:', error);
        showToast(`[-] Error generating configs: ${error.message || error}`, true);
    } finally {
        generateBtn.disabled = false;
        generateBtn.textContent = '⚡ Generate VFIO Configs';
    }
}

async function loadSystemReport() {
    const refreshBtn = document.getElementById('refresh-btn');
    refreshBtn.disabled = true;
    refreshBtn.textContent = 'Scanning...';

    try {
        const report = await invoke('get_system_report');

        // Update Summary
        document.getElementById('iommu-count').textContent = report.iommu_count > 0 ? `${report.iommu_count} active` : '0 (Disabled or unavailable)';
        document.getElementById('display-manager').textContent = report.display_manager;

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
                    <div class="siblings-list">
                        <strong>IOMMU Group Sibling Devices:</strong>
                        ${gpu.siblings.length === 0 ? '<span> (none)</span>' : `<ul>${gpu.siblings.map(s => `<li>${s}</li>`).join('')}</ul>`}
                    </div>
                </div>
            `).join('');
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

    } catch (error) {
        console.error('Failed to get system report:', error);
        document.getElementById('iommu-count').textContent = 'Error';
        document.getElementById('display-manager').textContent = 'Error';
        document.getElementById('gpus-container').innerHTML = `<p class="placeholder" style="color: #f85149;">Failed to load system report: ${error.message || error}</p>`;
        document.getElementById('preflight-container').innerHTML = `<p class="placeholder" style="color: #f85149;">Error running pre-flight checks: ${error.message || error}</p>`;
        alert('Failed to load system report: ' + error);
    } finally {
        refreshBtn.disabled = false;
        refreshBtn.textContent = '🔄 Refresh Scan';
    }
}

document.getElementById('refresh-btn').addEventListener('click', () => {
    loadSystemReport();
    loadUsbDevices();
    loadVms();
});

document.getElementById('generate-btn').addEventListener('click', generateConfigs);

window.addEventListener('DOMContentLoaded', () => {
    loadSystemReport();
    loadUsbDevices();
    loadVms();
});
