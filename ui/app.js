const { invoke } = window.__TAURI__.core;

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

document.getElementById('refresh-btn').addEventListener('click', loadSystemReport);

window.addEventListener('DOMContentLoaded', () => {
    loadSystemReport();
});
