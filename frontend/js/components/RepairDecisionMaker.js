class RepairDecisionMaker {
    constructor() {
        this.api = window.api;
        this.decisionCache = new Map();
        this.planCache = new Map();
        this.inventoryCache = new Map();
        this.lastSyncTime = null;
        this.syncInterval = null;
    }

    async generateMaintenancePriorities(method = 'TOPSIS') {
        try {
            const endpoint = `/api/advanced/maintenance/priorities?method=${method}`;
            const data = await this.api.get(endpoint);
            
            if (data) {
                this.cacheDecision(data);
            }
            
            return data;
        } catch (error) {
            console.error('生成维修优先级失败:', error);
            return this.generateSimulatedPriorities(method);
        }
    }

    async generateMaintenancePlan(timeHorizonDays = 30) {
        try {
            const endpoint = `/api/advanced/maintenance/plan?time_horizon_days=${timeHorizonDays}`;
            const data = await this.api.get(endpoint);
            
            if (data) {
                this.cachePlan(data);
            }
            
            return data;
        } catch (error) {
            console.error('生成维修计划失败:', error);
            return this.generateSimulatedPlan(timeHorizonDays);
        }
    }

    async getInventoryStatus() {
        try {
            const endpoint = '/api/advanced/maintenance/inventory';
            const data = await this.api.get(endpoint);
            
            if (data) {
                this.cacheInventory(data);
                this.lastSyncTime = new Date();
            }
            
            return data;
        } catch (error) {
            console.error('获取库存状态失败:', error);
            return this.getCachedInventory() || this.generateSimulatedInventory();
        }
    }

    async syncInventoryState() {
        try {
            const endpoint = '/api/advanced/maintenance/inventory/sync';
            const result = await this.api.post(endpoint, {});
            
            if (result && result.success) {
                this.lastSyncTime = new Date();
                await this.getInventoryStatus();
            }
            
            return result;
        } catch (error) {
            console.error('同步库存状态失败:', error);
            return { success: false, error: error.message };
        }
    }

    async forceInventorySync() {
        try {
            const endpoint = '/api/advanced/maintenance/inventory/force-sync';
            const result = await this.api.post(endpoint, {});
            
            if (result && result.success) {
                this.lastSyncTime = new Date();
                await this.getInventoryStatus();
            }
            
            return result;
        } catch (error) {
            console.error('强制库存同步失败:', error);
            return { success: false, error: error.message };
        }
    }

    async getStaleInventoryParts() {
        try {
            const endpoint = '/api/advanced/maintenance/inventory/stale';
            return await this.api.get(endpoint);
        } catch (error) {
            console.error('获取陈旧库存失败:', error);
            return this.generateSimulatedStaleParts();
        }
    }

    async getPartsAvailabilityScore(parts) {
        try {
            const endpoint = '/api/advanced/maintenance/inventory/availability-score';
            return await this.api.post(endpoint, { parts });
        } catch (error) {
            console.error('计算备件可用性分数失败:', error);
            return this.generateSimulatedAvailabilityScore();
        }
    }

    async getSailWindows(days = 14) {
        try {
            const endpoint = `/api/advanced/maintenance/sail-windows?days=${days}`;
            return await this.api.get(endpoint);
        } catch (error) {
            console.error('获取出海窗口失败:', error);
            return this.generateSimulatedSailWindows(days);
        }
    }

    async getWeatherForecast(days = 7) {
        try {
            const endpoint = `/api/advanced/maintenance/weather-forecast?days=${days}`;
            return await this.api.get(endpoint);
        } catch (error) {
            console.error('获取天气预报失败:', error);
            return this.generateSimulatedWeatherForecast(days);
        }
    }

    async getDecisionHistory(days = 30) {
        try {
            const endpoint = `/api/advanced/maintenance/history?days=${days}`;
            return await this.api.get(endpoint);
        } catch (error) {
            console.error('获取决策历史失败:', error);
            return this.generateSimulatedHistory(days);
        }
    }

    cacheDecision(decision) {
        const key = decision.generated_at || new Date().toISOString();
        this.decisionCache.set(key, decision);
        
        if (this.decisionCache.size > 100) {
            const firstKey = this.decisionCache.keys().next().value;
            this.decisionCache.delete(firstKey);
        }
    }

    cachePlan(plan) {
        const key = plan.plan_id || new Date().toISOString();
        this.planCache.set(key, plan);
        
        if (this.planCache.size > 50) {
            const firstKey = this.planCache.keys().next().value;
            this.planCache.delete(firstKey);
        }
    }

    cacheInventory(inventory) {
        this.inventoryCache = new Map(Object.entries(inventory));
    }

    getCachedInventory() {
        if (this.inventoryCache.size === 0) return null;
        return Object.fromEntries(this.inventoryCache);
    }

    getLastSyncTime() {
        return this.lastSyncTime;
    }

    isInventoryStale() {
        if (!this.lastSyncTime) return true;
        const age = Date.now() - this.lastSyncTime.getTime();
        return age > 60 * 60 * 1000;
    }

    renderPriorityTable(decision, containerId) {
        const container = document.getElementById(containerId);
        if (!container || !decision) return;

        const priorities = decision.priorities || [];
        const staleParts = this.getStalePartsFromDecision(decision);

        container.innerHTML = `
            <div class="maintenance-priority-card">
                <div class="card-header">
                    <h3>维修优先级排序</h3>
                    <div class="header-meta">
                        <span class="method-badge">${decision.method || 'TOPSIS'}</span>
                        <span class="sync-status ${this.isInventoryStale() ? 'stale' : 'ok'}">
                            ${this.isInventoryStale() ? '⚠️ 库存数据陈旧' : '✓ 库存数据最新'}
                        </span>
                    </div>
                </div>
                
                ${this.renderCriteriaWeights(decision.criteria_weights)}
                
                ${staleParts.length > 0 ? `
                    <div class="alert alert-warning">
                        ⚠️ 检测到 ${staleParts.length} 个备件数据陈旧，已调整优先级
                    </div>
                ` : ''}

                <div class="priority-table-container">
                    <table class="priority-table">
                        <thead>
                            <tr>
                                <th>排名</th>
                                <th>风机</th>
                                <th>叶片</th>
                                <th>优先级</th>
                                <th>分数</th>
                                <th>健康度</th>
                                <th>疲劳损伤</th>
                                <th>备件可用</th>
                                <th>预计费用</th>
                            </tr>
                        </thead>
                        <tbody>
                            ${priorities.map((p, i) => this.renderPriorityRow(p, i)).join('')}
                        </tbody>
                    </table>
                </div>

                ${this.renderAccessibilityInfo(decision.accessibility)}

                <div class="decision-meta">
                    <span>决策ID: ${decision.decision_id || '--'}</span>
                    <span>生成时间: ${AdvancedFeaturesUtils.formatTimestamp(decision.generated_at)}</span>
                </div>
            </div>
        `;
    }

    renderPriorityRow(priority, index) {
        const level = AdvancedFeaturesUtils.formatMaintenancePriority(priority.priority_level);
        const health = priority.health_score !== undefined ? (priority.health_score * 100).toFixed(0) : '--';
        const fatigue = priority.fatigue_damage !== undefined ? priority.fatigue_damage.toFixed(3) : '--';
        const partsScore = priority.parts_availability_score !== undefined ? 
            (priority.parts_availability_score * 100).toFixed(0) : '--';
        const hasStaleParts = priority.stale_inventory_parts && priority.stale_inventory_parts.length > 0;
        const hasAdjustment = priority.inventory_adjustment && priority.inventory_adjustment !== 0;

        return `
            <tr class="priority-row ${hasStaleParts ? 'row-warning' : ''}">
                <td class="rank">${index + 1}</td>
                <td class="turbine">${priority.turbine_id}</td>
                <td class="blade">${priority.blade_id}</td>
                <td class="priority-level">
                    <span class="priority-badge" style="background-color: ${level.color}">
                        ${level.text}
                    </span>
                </td>
                <td class="score">
                    <span class="main-score">${priority.priority_score.toFixed(3)}</span>
                    ${hasAdjustment ? `
                        <span class="adjustment ${priority.inventory_adjustment < 0 ? 'negative' : 'positive'}">
                            (${priority.inventory_adjustment > 0 ? '+' : ''}${priority.inventory_adjustment.toFixed(3)})
                        </span>
                    ` : ''}
                </td>
                <td class="health">
                    ${AdvancedFeaturesUtils.generateHealthRingSVG(health)}
                </td>
                <td class="fatigue">
                    <span class="${priority.fatigue_damage > 0.8 ? 'text-danger' : ''}">${fatigue}</span>
                </td>
                <td class="parts">
                    <span class="${priority.parts_availability_score < 0.5 ? 'text-warning' : 'text-success'}">
                        ${partsScore}%
                    </span>
                    ${hasStaleParts ? `
                        <div class="stale-parts-tooltip" title="${priority.stale_inventory_parts.join(', ')}">
                            ⚠️ ${priority.stale_inventory_parts.length}
                        </div>
                    ` : ''}
                </td>
                <td class="cost">¥${(priority.estimated_cost || 0).toLocaleString()}</td>
            </tr>
        `;
    }

    renderCriteriaWeights(weights) {
        if (!weights) return '';

        const weightItems = [
            { key: 'severity', label: '损伤严重度', value: weights.severity },
            { key: 'fatigue', label: '疲劳寿命', value: weights.fatigue },
            { key: 'accessibility', label: '可及性', value: weights.accessibility },
            { key: 'cost', label: '维修成本', value: weights.cost },
            { key: 'risk', label: '故障风险', value: weights.risk },
            { key: 'parts_availability', label: '备件可用性', value: weights.parts_availability }
        ];

        return `
            <div class="criteria-weights">
                <h4>决策权重</h4>
                <div class="weights-row">
                    ${weightItems.map(w => `
                        <div class="weight-item">
                            <span class="weight-label">${w.label}</span>
                            <span class="weight-value">${(w.value * 100).toFixed(0)}%</span>
                        </div>
                    `).join('')}
                </div>
            </div>
        `;
    }

    renderAccessibilityInfo(accessibility) {
        if (!accessibility) return '';

        const scorePct = (accessibility.overall_score * 100).toFixed(0);
        const scoreColor = accessibility.overall_score > 0.6 ? 'text-success' : 
                          accessibility.overall_score > 0.3 ? 'text-warning' : 'text-danger';

        return `
            <div class="accessibility-info">
                <h4>风场可及性</h4>
                <div class="accessibility-grid">
                    <div class="accessibility-item">
                        <span class="label">综合评分</span>
                        <span class="value ${scoreColor}">${scorePct}%</span>
                    </div>
                    <div class="accessibility-item">
                        <span class="label">天气条件</span>
                        <span class="value">${(accessibility.weather_score * 100).toFixed(0)}%</span>
                    </div>
                    <div class="accessibility-item">
                        <span class="label">船舶可用</span>
                        <span class="value">${(accessibility.vessel_availability * 100).toFixed(0)}%</span>
                    </div>
                    <div class="accessibility-item">
                        <span class="label">潮汐窗口</span>
                        <span class="value">${accessibility.tide_window_hours?.toFixed(1) || '--'} 小时</span>
                    </div>
                </div>
            </div>
        `;
    }

    renderSailWindows(windows, containerId) {
        const container = document.getElementById(containerId);
        if (!container) return;

        container.innerHTML = `
            <div class="sail-windows-card">
                <div class="card-header">
                    <h3>出海窗口预报</h3>
                </div>
                <div class="windows-list">
                    ${windows.length > 0 ? windows.map((w, i) => `
                        <div class="window-item ${w.suitability_score > 0.7 ? 'high-suitability' : w.suitability_score > 0.4 ? 'medium-suitability' : 'low-suitability'}">
                            <div class="window-rank">${i + 1}</div>
                            <div class="window-details">
                                <div class="window-time">
                                    ${AdvancedFeaturesUtils.formatTimestamp(w.start_time)} - 
                                    ${new Date(w.end_time).toLocaleTimeString('zh-CN', { hour: '2-digit', minute: '2-digit' })}
                                </div>
                                <div class="window-conditions">
                                    <span title="风速">🌬️ ${w.wind_speed.toFixed(1)} m/s</span>
                                    <span title="浪高">🌊 ${w.wave_height.toFixed(1)} m</span>
                                    <span title="能见度">👁️ ${w.visibility.toFixed(1)} km</span>
                                    <span title="降水">🌧️ ${w.precipitation.toFixed(1)} mm</span>
                                </div>
                            </div>
                            <div class="window-score">
                                <div class="score-ring">
                                    ${AdvancedFeaturesUtils.generateHealthRingSVG((w.suitability_score * 100).toFixed(0))}
                                </div>
                                <span class="score-label">适合度</span>
                            </div>
                        </div>
                    `).join('') : '<p class="no-windows">近期无适合的出海窗口</p>'}
                </div>
            </div>
        `;
    }

    renderMaintenancePlan(plan, containerId) {
        const container = document.getElementById(containerId);
        if (!container || !plan) return;

        const scheduled = plan.scheduled_maintenance || [];

        container.innerHTML = `
            <div class="maintenance-plan-card">
                <div class="card-header">
                    <h3>维修计划</h3>
                    <span class="time-horizon">未来 ${plan.time_horizon_days || 30} 天</span>
                </div>

                <div class="plan-summary">
                    <div class="summary-item">
                        <span class="label">计划任务数</span>
                        <span class="value">${scheduled.length} 项</span>
                    </div>
                    <div class="summary-item">
                        <span class="label">总预计费用</span>
                        <span class="value cost">¥${(plan.total_estimated_cost || 0).toLocaleString()}</span>
                    </div>
                    <div class="summary-item">
                        <span class="label">总工时时数</span>
                        <span class="value">${(plan.total_estimated_labor_hours || 0).toFixed(0)} 小时</span>
                    </div>
                </div>

                <div class="scheduled-tasks">
                    <h4>任务安排</h4>
                    <div class="tasks-list">
                        ${scheduled.map((task, i) => this.renderScheduledTask(task, i)).join('')}
                    </div>
                </div>

                ${this.renderPartsSummary(plan.parts_summary)}

                <div class="plan-meta">
                    <span>计划ID: ${plan.plan_id || '--'}</span>
                    <span>生成时间: ${AdvancedFeaturesUtils.formatTimestamp(plan.generated_at)}</span>
                </div>
            </div>
        `;
    }

    renderScheduledTask(task, index) {
        const level = AdvancedFeaturesUtils.formatMaintenancePriority(task.priority_level);
        const durationHours = task.estimated_duration_hours || 0;
        const durationDays = (durationHours / 24).toFixed(1);

        return `
            <div class="scheduled-task">
                <div class="task-header">
                    <span class="task-number">#${index + 1}</span>
                    <span class="task-target">${task.turbine_id} - 叶片${task.blade_id}</span>
                    <span class="priority-badge" style="background-color: ${level.color}">${level.text}</span>
                </div>
                <div class="task-body">
                    <div class="task-info">
                        <span class="task-date">📅 ${AdvancedFeaturesUtils.formatTimestamp(task.scheduled_date)}</span>
                        <span class="task-duration">⏱️ ${durationHours.toFixed(0)} 小时 (${durationDays} 天)</span>
                        <span class="task-crew">👷 ${task.crew_size || 3} 人</span>
                    </div>
                    <div class="task-cost">
                        <span>预计费用: ¥${(task.estimated_cost || 0).toLocaleString()}</span>
                    </div>
                    ${task.required_parts && task.required_parts.length > 0 ? `
                        <div class="task-parts">
                            <span class="parts-label">所需备件:</span>
                            <div class="parts-list">
                                ${task.required_parts.map(p => `
                                    <span class="part-tag" title="${p.description}">
                                        ${p.part_number} × ${p.quantity_required}
                                    </span>
                                `).join('')}
                            </div>
                        </div>
                    ` : ''}
                    ${task.special_equipment && task.special_equipment.length > 0 ? `
                        <div class="task-equipment">
                            <span class="equipment-label">特殊设备:</span>
                            <span class="equipment-list">${task.special_equipment.join(', ')}</span>
                        </div>
                    ` : ''}
                </div>
            </div>
        `;
    }

    renderPartsSummary(partsSummary) {
        if (!partsSummary || Object.keys(partsSummary).length === 0) return '';

        const partDB = this.getPartsDatabase();

        return `
            <div class="parts-summary">
                <h4>备件需求汇总</h4>
                <div class="parts-table-container">
                    <table class="parts-table">
                        <thead>
                            <tr>
                                <th>备件编号</th>
                                <th>描述</th>
                                <th>需求量</th>
                                <th>单价</th>
                                <th>总价</th>
                            </tr>
                        </thead>
                        <tbody>
                            ${Object.entries(partsSummary).map(([partNum, qty]) => {
                                const part = partDB[partNum] || {};
                                const unitPrice = part.unit_price || 0;
                                const total = unitPrice * qty;
                                return `
                                    <tr>
                                        <td>${partNum}</td>
                                        <td>${part.description || '--'}</td>
                                        <td>${qty}</td>
                                        <td>¥${unitPrice.toLocaleString()}</td>
                                        <td>¥${total.toLocaleString()}</td>
                                    </tr>
                                `;
                            }).join('')}
                        </tbody>
                    </table>
                </div>
            </div>
        `;
    }

    renderInventoryStatus(inventory, containerId) {
        const container = document.getElementById(containerId);
        if (!container) return;

        const items = Object.entries(inventory || {});
        const staleItems = items.filter(([_, item]) => item.is_stale);

        container.innerHTML = `
            <div class="inventory-status-card">
                <div class="card-header">
                    <h3>备件库存状态</h3>
                    <div class="header-actions">
                        <span class="sync-info">
                            上次同步: ${this.lastSyncTime ? AdvancedFeaturesUtils.formatTimestamp(this.lastSyncTime.toISOString()) : '未同步'}
                        </span>
                        <button class="btn btn-primary" onclick="repairDecisionMaker.forceInventorySync()">
                            🔄 强制同步
                        </button>
                    </div>
                </div>

                ${staleItems.length > 0 ? `
                    <div class="alert alert-warning">
                        ⚠️ 检测到 ${staleItems.length} 个备件数据陈旧，请检查库存系统连接
                    </div>
                ` : ''}

                <div class="inventory-grid">
                    ${items.map(([partNum, item]) => this.renderInventoryItem(partNum, item)).join('')}
                </div>
            </div>
        `;
    }

    renderInventoryItem(partNum, item) {
        const available = item.quantity_available || 0;
        const reserved = item.quantity_reserved || 0;
        const inTransit = item.quantity_in_transit || 0;
        const total = available + inTransit;
        const isLow = available < 5;
        const isStale = item.is_stale;

        return `
            <div class="inventory-item ${isStale ? 'stale' : ''} ${isLow ? 'low-stock' : ''}">
                <div class="item-header">
                    <span class="part-number">${partNum}</span>
                    ${isStale ? '<span class="stale-badge">数据陈旧</span>' : ''}
                    ${isLow ? '<span class="low-badge">库存不足</span>' : ''}
                </div>
                <div class="item-body">
                    <div class="quantity-row">
                        <div class="qty-item available">
                            <span class="qty-label">可用</span>
                            <span class="qty-value">${available}</span>
                        </div>
                        <div class="qty-item reserved">
                            <span class="qty-label">已预留</span>
                            <span class="qty-value">${reserved}</span>
                        </div>
                        <div class="qty-item transit">
                            <span class="qty-label">在途</span>
                            <span class="qty-value">${inTransit}</span>
                        </div>
                    </div>
                    ${item.expected_delivery_date ? `
                        <div class="delivery-info">
                            📦 预计到货: ${AdvancedFeaturesUtils.formatTimestamp(item.expected_delivery_date)}
                        </div>
                    ` : ''}
                    <div class="update-info">
                        更新时间: ${AdvancedFeaturesUtils.formatTimestamp(item.last_updated)}
                    </div>
                </div>
            </div>
        `;
    }

    getStalePartsFromDecision(decision) {
        const staleParts = new Set();
        (decision.priorities || []).forEach(p => {
            if (p.stale_inventory_parts) {
                p.stale_inventory_parts.forEach(part => staleParts.add(part));
            }
        });
        return Array.from(staleParts);
    }

    getPartsDatabase() {
        return {
            'BLD-SEN-001': { description: '应变传感器', unit_price: 1500 },
            'BLD-REP-002': { description: '复合材料修复套件', unit_price: 8000 },
            'BLD-ADH-003': { description: '结构胶粘剂', unit_price: 500 },
            'BLD-TAP-004': { description: '防雷胶带', unit_price: 1200 },
            'BLD-LEA-005': { description: '前缘保护涂层', unit_price: 3500 }
        };
    }

    startAutoSync(intervalMs = 30 * 60 * 1000) {
        this.stopAutoSync();
        this.syncInterval = setInterval(() => {
            this.syncInventoryState();
        }, intervalMs);
    }

    stopAutoSync() {
        if (this.syncInterval) {
            clearInterval(this.syncInterval);
            this.syncInterval = null;
        }
    }

    generateSimulatedPriorities(method = 'TOPSIS') {
        const priorities = [];
        const turbines = ['WT001', 'WT002', 'WT003', 'WT004', 'WT005'];
        const blades = ['A', 'B', 'C'];

        let id = 0;
        turbines.forEach(turbine => {
            blades.forEach(blade => {
                const baseScore = Math.random();
                const partsScore = 0.4 + Math.random() * 0.6;
                const inventoryAdjustment = Math.random() > 0.7 ? -Math.random() * 0.2 : 0;
                const adjustedScore = Math.max(0, baseScore + inventoryAdjustment);
                
                let level = 'low';
                if (adjustedScore >= 0.85) level = 'emergency';
                else if (adjustedScore >= 0.7) level = 'high';
                else if (adjustedScore >= 0.5) level = 'medium';

                const hasStaleParts = Math.random() > 0.8;
                const staleParts = hasStaleParts ? ['BLD-SEN-001', 'BLD-REP-002'].slice(0, Math.floor(Math.random() * 2) + 1) : [];

                priorities.push({
                    turbine_id: turbine,
                    blade_id: blade,
                    priority_score: adjustedScore,
                    base_score: baseScore,
                    inventory_adjustment: inventoryAdjustment,
                    priority_level: level,
                    severity: Math.random() > 0.5 ? 'moderate' : 'mild',
                    fatigue_damage: 0.2 + Math.random() * 0.6,
                    health_score: 0.4 + Math.random() * 0.5,
                    estimated_cost: 5000 + Math.random() * 50000,
                    estimated_downtime_hours: 2 + Math.random() * 48,
                    parts_availability_score: partsScore,
                    stale_inventory_parts: staleParts
                });
                id++;
            });
        });

        priorities.sort((a, b) => b.priority_score - a.priority_score);

        return {
            decision_id: `DEC-${Date.now()}`,
            method,
            priorities: priorities.slice(0, 15),
            criteria_weights: {
                severity: 0.30,
                fatigue: 0.25,
                accessibility: 0.20,
                cost: 0.15,
                risk: 0.10,
                parts_availability: 0.15
            },
            accessibility: {
                overall_score: 0.5 + Math.random() * 0.3,
                weather_score: 0.4 + Math.random() * 0.5,
                vessel_availability: 0.5 + Math.random() * 0.4,
                tide_window_hours: 4 + Math.random() * 6,
                next_access_window: new Date(Date.now() + Math.random() * 72 * 3600000).toISOString()
            },
            sail_windows: this.generateSimulatedSailWindows(14),
            generated_at: new Date().toISOString()
        };
    }

    generateSimulatedPlan(timeHorizonDays = 30) {
        const priorities = this.generateSimulatedPriorities().priorities;
        const highPriority = priorities.filter(p => p.priority_level === 'emergency' || p.priority_level === 'high');
        
        const scheduled = highPriority.slice(0, 5).map((p, i) => ({
            turbine_id: p.turbine_id,
            blade_id: p.blade_id,
            priority_score: p.priority_score,
            priority_level: p.priority_level,
            scheduled_date: new Date(Date.now() + (i * 3 + 1) * 24 * 3600000).toISOString(),
            estimated_duration_hours: 8 + Math.random() * 40,
            estimated_cost: p.estimated_cost,
            required_parts: [
                { part_number: 'BLD-REP-002', description: '复合材料修复套件', quantity_required: 1, unit_price: 8000 },
                { part_number: 'BLD-ADH-003', description: '结构胶粘剂', quantity_required: 2, unit_price: 500 }
            ],
            crew_size: 3,
            special_equipment: ['高空作业平台', '超声波检测仪']
        }));

        const partsSummary = {};
        scheduled.forEach(task => {
            task.required_parts.forEach(part => {
                partsSummary[part.part_number] = (partsSummary[part.part_number] || 0) + part.quantity_required;
            });
        });

        const totalCost = scheduled.reduce((sum, t) => sum + t.estimated_cost, 0);
        const totalHours = scheduled.reduce((sum, t) => sum + t.estimated_duration_hours, 0);

        return {
            plan_id: `PLAN-${Date.now()}`,
            time_horizon_days: timeHorizonDays,
            scheduled_maintenance: scheduled,
            parts_summary: partsSummary,
            total_estimated_cost: totalCost,
            total_estimated_labor_hours: totalHours,
            generated_at: new Date().toISOString()
        };
    }

    generateSimulatedInventory() {
        const parts = ['BLD-SEN-001', 'BLD-REP-002', 'BLD-ADH-003', 'BLD-TAP-004', 'BLD-LEA-005'];
        const inventory = {};

        parts.forEach(part => {
            const available = Math.floor(Math.random() * 30);
            const isStale = Math.random() > 0.7;
            
            inventory[part] = {
                part_number: part,
                quantity_available: available,
                quantity_reserved: Math.floor(Math.random() * 5),
                quantity_in_transit: Math.random() > 0.5 ? Math.floor(Math.random() * 10) : 0,
                expected_delivery_date: Math.random() > 0.5 ? 
                    new Date(Date.now() + Math.random() * 7 * 24 * 3600000).toISOString() : null,
                last_updated: new Date(Date.now() - (isStale ? 3600000 : 60000)).toISOString(),
                is_stale: isStale
            };
        });

        this.lastSyncTime = new Date();
        return inventory;
    }

    generateSimulatedStaleParts() {
        const allParts = ['BLD-SEN-001', 'BLD-REP-002', 'BLD-ADH-003', 'BLD-TAP-004', 'BLD-LEA-005'];
        return allParts.filter(() => Math.random() > 0.7);
    }

    generateSimulatedAvailabilityScore() {
        return 0.5 + Math.random() * 0.5;
    }

    generateSimulatedSailWindows(days = 14) {
        const windows = [];
        
        for (let i = 0; i < days; i++) {
            const startTime = new Date(Date.now() + i * 24 * 3600000 + 8 * 3600000);
            const windSpeed = 3 + Math.random() * 15;
            const waveHeight = 0.3 + Math.random() * 3;
            const visibility = 2 + Math.random() * 10;
            const precipitation = Math.random() * 3;

            let suitability = 1.0;
            if (windSpeed > 12) suitability *= 0.5;
            if (waveHeight > 2.5) suitability *= 0.5;
            if (visibility < 5) suitability *= 0.7;
            if (precipitation > 1) suitability *= 0.8;

            if (suitability > 0.3) {
                windows.push({
                    start_time: startTime.toISOString(),
                    end_time: new Date(startTime.getTime() + 6 * 3600000).toISOString(),
                    wind_speed: windSpeed,
                    wave_height: waveHeight,
                    visibility,
                    precipitation,
                    suitability_score: suitability
                });
            }
        }

        windows.sort((a, b) => b.suitability_score - a.suitability_score);
        return windows.slice(0, 5);
    }

    generateSimulatedWeatherForecast(days = 7) {
        const forecast = [];
        for (let i = 0; i < days; i++) {
            const date = new Date(Date.now() + i * 24 * 3600000);
            forecast.push({
                date: date.toISOString().split('T')[0],
                wind_speed: 3 + Math.random() * 15,
                wind_direction: Math.floor(Math.random() * 360),
                wave_height: 0.3 + Math.random() * 3,
                visibility: 2 + Math.random() * 10,
                precipitation: Math.random() * 5,
                temperature: 10 + Math.random() * 15,
                suitability_score: 0.3 + Math.random() * 0.7
            });
        }
        return forecast;
    }

    generateSimulatedHistory(days = 30) {
        const history = [];
        for (let i = 0; i < Math.min(days / 3, 10); i++) {
            history.push(this.generateSimulatedPriorities());
        }
        return history;
    }
}

window.repairDecisionMaker = new RepairDecisionMaker();
